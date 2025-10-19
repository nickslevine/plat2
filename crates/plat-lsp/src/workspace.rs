use plat_ast::Program;
use plat_modules::ModuleResolver;
use plat_parser::Parser;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_lsp::lsp_types::Url;

/// Represents a parsed document in the workspace cache
#[derive(Debug, Clone)]
pub struct CachedDocument {
    /// File URI
    pub uri: Url,
    /// File path
    pub path: PathBuf,
    /// Parsed AST
    pub ast: Program,
    /// Source content
    pub content: String,
}

/// Workspace-wide cache of parsed documents
#[derive(Clone)]
pub struct WorkspaceCache {
    /// Map of file URI to parsed document
    documents: HashMap<String, CachedDocument>,
    /// Module resolver for finding files
    module_resolver: Option<Arc<RwLock<ModuleResolver>>>,
    /// Workspace root directory
    workspace_root: Option<PathBuf>,
}

impl std::fmt::Debug for WorkspaceCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceCache")
            .field("documents", &self.documents.len())
            .field("workspace_root", &self.workspace_root)
            .finish()
    }
}

impl WorkspaceCache {
    pub fn new() -> Self {
        Self {
            documents: HashMap::new(),
            module_resolver: None,
            workspace_root: None,
        }
    }

    /// Initialize the workspace cache with root directory
    pub fn init(&mut self, workspace_root: PathBuf) {
        self.workspace_root = Some(workspace_root.clone());

        // Create module resolver with workspace root and stdlib directory
        let stdlib_dir = workspace_root.join("stdlib");
        let resolver = ModuleResolver::new(workspace_root, stdlib_dir);
        self.module_resolver = Some(Arc::new(RwLock::new(resolver)));
    }

    /// Get a cached document by URI
    pub fn get(&self, uri: &str) -> Option<&CachedDocument> {
        self.documents.get(uri)
    }

    /// Add or update a document in the cache
    pub fn insert(&mut self, uri: String, doc: CachedDocument) {
        self.documents.insert(uri, doc);
    }

    /// Remove a document from the cache
    pub fn remove(&mut self, uri: &str) {
        self.documents.remove(uri);
    }

    /// Get workspace root directory
    pub fn workspace_root(&self) -> Option<&PathBuf> {
        self.workspace_root.as_ref()
    }
}

/// Index all .plat files in the workspace
pub async fn index_workspace(
    cache: Arc<RwLock<WorkspaceCache>>,
    workspace_root: PathBuf,
) -> anyhow::Result<()> {
    use std::fs;

    // Find all .plat files recursively
    let plat_files = find_plat_files(&workspace_root)?;

    for file_path in plat_files {
        // Skip if we can't read the file
        let content = match fs::read_to_string(&file_path) {
            Ok(c) => c,
            Err(_) => continue,
        };

        // Parse the file
        let filename = file_path.to_str().unwrap_or("");
        let parser = match Parser::with_filename(&content, filename) {
            Ok(p) => p,
            Err(_) => continue,
        };

        let ast = match parser.parse() {
            Ok(a) => a,
            Err(_) => continue,
        };

        // Create URI from file path
        let uri = match Url::from_file_path(&file_path) {
            Ok(u) => u,
            Err(_) => continue,
        };

        // Store in cache
        let cached_doc = CachedDocument {
            uri: uri.clone(),
            path: file_path.clone(),
            ast,
            content,
        };

        let mut cache_guard = cache.write().await;
        cache_guard.insert(uri.to_string(), cached_doc);

        // Register module with resolver if this file has a module declaration
        // This will be used for cross-module resolution
        // We'll handle this later in the module resolution step
    }

    Ok(())
}

/// Recursively find all .plat files in a directory
pub fn find_plat_files(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    use std::fs;

    let mut plat_files = Vec::new();

    if !dir.is_dir() {
        return Ok(plat_files);
    }

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();

        if path.is_dir() {
            // Skip hidden directories and target/build directories
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.starts_with('.') || name == "target" || name == "build" {
                    continue;
                }
            }
            // Recursively search subdirectories
            plat_files.extend(find_plat_files(&path)?);
        } else if path.extension().and_then(|e| e.to_str()) == Some("plat") {
            plat_files.push(path);
        }
    }

    Ok(plat_files)
}

/// Update a single file in the workspace cache
pub async fn update_workspace_cache(
    cache: Arc<RwLock<WorkspaceCache>>,
    uri: &Url,
    content: &str,
) {
    let filename = uri.path();

    // Try to parse the file
    let parser = match Parser::with_filename(content, filename) {
        Ok(p) => p,
        Err(_) => return, // Can't parse, skip cache update
    };

    let ast = match parser.parse() {
        Ok(a) => a,
        Err(_) => return, // Parse error, skip cache update
    };

    // Get file path
    let file_path = match uri.to_file_path() {
        Ok(p) => p,
        Err(_) => return,
    };

    // Update cache
    let cached_doc = CachedDocument {
        uri: uri.clone(),
        path: file_path,
        ast,
        content: content.to_string(),
    };

    let mut cache_guard = cache.write().await;
    cache_guard.insert(uri.to_string(), cached_doc);
}
