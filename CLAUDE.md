# Plat Language Compiler - Development Guide

A modern compiled language with native code generation (Rust + Cranelift), strong static typing, OOP, algebraic data types, generics, and GC-managed memory.

**For language reference, see PLAT.md**

---

## Quick Start

```bash
plat run main.plat           # Compile and run
plat build                   # Build all .plat files
plat test                    # Run all tests
plat test -f pattern         # Filter tests
plat bench                   # Run benchmarks
plat fmt file.plat           # Format code
```

---

## Project Structure

```
plat2/
├── plat-cli/         # Main binary, CLI commands
├── plat-lexer/       # Tokenization
├── plat-parser/      # Recursive-descent parser
├── plat-ast/         # Abstract syntax tree
├── plat-hir/         # Type checking & semantic analysis
├── plat-codegen/     # Cranelift IR generation
├── plat-runtime/     # GC bindings, built-in functions
├── plat-fmt/         # Code formatter
├── plat-diags/       # Error reporting (Ariadne)
└── plat-modules/     # Module resolution & dependency graphs
```

---

## Current Status

### ✅ Production Ready
- Complete compiler pipeline (lexer → parser → HIR → codegen)
- OOP: Classes, single inheritance, virtual methods, polymorphism with vtables ✨
- Generics: Generic functions and classes with monomorphization
- Pattern matching: Enums with exhaustiveness checking
- Collections: `List[T]`, `Dict[K, V]`, `Set[T]` with full type safety
- Error handling: `Option<T>`, `Result<T, E>` with `?` operator (basic)
- Module system: Cross-module calls with visibility enforcement
- Testing: Built-in framework with filtering, lifecycle hooks
- Benchmarking: Automatic timing and statistics
- Numeric types: Full support (Int8-64, Float8-64) with typed literals
- String interpolation with expression evaluation
- Type casting: `cast(value = x, target = Type)`
- Named arguments (required) with default values
- Networking: TCP functions (listen, accept, connect, read, write)
- File system: Full I/O, metadata, directories, permissions, symlinks
- Regular expressions: Compiled patterns with automatic cleanup
- Terminal colors/styles: ANSI escape codes via std::term
- Concurrency: Green threads, work-stealing scheduler, `concurrent {}`/`spawn {}`
- Parallel iteration: `List.chunk()` for data parallelism
- Resource management: GC finalizers for automatic cleanup
- Beautiful error messages: Ariadne diagnostics with suggestions

### 🚧 Known Issues

**Method Inheritance**
- **Status**: Child classes do NOT inherit methods from parent classes
- **Workaround**: Each child class must re-declare all methods (can override virtual methods)
- **Impact**: More boilerplate code required, but polymorphism still works
- **Example**: `class Dog : Animal` can override `Animal`'s virtual methods but won't automatically get non-virtual methods

### 📋 TODO (Stretch Goals)
- [ ] **Implement method inheritance** - Auto-copy parent methods to child classes
- [ ] Never type for unreachable code
- [ ] Generic constraints (`T: Display`)
- [ ] Complete `?` operator with proper early returns
- [ ] `if let` pattern matching
- [ ] Main function Result/Option return types
- [ ] `unwrap()`, `unwrap_or()`, `expect()` methods
- [ ] Syntactic sugar: `parallel_for_each()`, `parallel_map()`, `parallel_reduce()`

---

## Development Principles

1. **TDD First**: Write failing tests, make them pass, refactor
2. **No Fake Wiring**: Never hard-code outputs to look correct
3. **Frequent Commits**: Commit after each green step
4. **Maintain Documentation**: Update CLAUDE.md as features are added
5. **Helpful Errors**: Always add clear compiler error messages with suggestions

---

## Key Implementation Notes

### Compiler Pipeline
- Lexer → Parser → HIR (type checking) → Codegen (Cranelift)
- Monomorphization for generics (specialization per concrete usage)
- Vtables for dynamic dispatch (fully working polymorphism)
- Module dependency graph with topological sort
- Name mangling for cross-module linking

### Type System
- Explicit type annotations (no inference)
- Naming conventions enforced at compile-time (snake_case/TitleCase)
- Visibility: private by default, `pub` for public access
- Newtypes: distinct types with zero runtime overhead

### Runtime
- Boehm GC for memory management
- PlatString: UTF-8, immutable, GC-allocated
- File descriptors: Network FDs (0-1999), File FDs (2000+)
- Green threads: Work-stealing scheduler with condition variables

### Testing
- Test discovery: Functions starting with `test_` in `test` blocks
- Lifecycle hooks: `before_each()` returns context, `after_each(ctx)` cleanup
- Filtering: `plat test -f pattern` supports glob patterns
- Statistics: Reports total, passed, failed counts

---

For detailed implementation history, see CLAUDE_ARCHIVE.md.
For language syntax and built-in functions, see PLAT.md.
