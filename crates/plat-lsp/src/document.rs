use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_lsp::lsp_types::Url;

/// Represents a single document in the workspace
#[derive(Debug, Clone)]
pub struct Document {
    pub uri: Url,
    pub content: String,
    pub version: i32,
}

impl Document {
    pub fn new(uri: Url, content: String, version: i32) -> Self {
        Self { uri, content, version }
    }

    pub fn update(&mut self, content: String, version: i32) {
        self.content = content;
        self.version = version;
    }
}

/// Thread-safe document store for managing open documents
#[derive(Debug, Clone)]
pub struct DocumentStore {
    documents: Arc<RwLock<HashMap<Url, Document>>>,
}

impl DocumentStore {
    pub fn new() -> Self {
        Self {
            documents: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Add or update a document
    pub async fn insert(&self, uri: Url, content: String, version: i32) {
        let mut docs = self.documents.write().await;
        docs.insert(uri.clone(), Document::new(uri, content, version));
    }

    /// Update an existing document
    pub async fn update(&self, uri: &Url, content: String, version: i32) {
        let mut docs = self.documents.write().await;
        if let Some(doc) = docs.get_mut(uri) {
            doc.update(content, version);
        }
    }

    /// Get a document by URI
    pub async fn get(&self, uri: &Url) -> Option<Document> {
        let docs = self.documents.read().await;
        docs.get(uri).cloned()
    }

    /// Remove a document
    pub async fn remove(&self, uri: &Url) {
        let mut docs = self.documents.write().await;
        docs.remove(uri);
    }

    /// Get all document URIs
    pub async fn all_uris(&self) -> Vec<Url> {
        let docs = self.documents.read().await;
        docs.keys().cloned().collect()
    }
}

impl Default for DocumentStore {
    fn default() -> Self {
        Self::new()
    }
}
