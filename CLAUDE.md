# 📜 Plat Language Compiler

**A modern compiled language with:**
- Native code generation (Rust + Cranelift)
- Strong static typing with explicit type annotations (no inference)
- Object-oriented programming (classes, inheritance, polymorphism)
- Algebraic data types (enums, pattern matching)
- Generic types and functions
- Module system with dependency resolution
- GC-managed memory

---

## 🎯 Core Language Features

### Type System
- **Primitives**: `Bool`, `Int8`, `Int16`, `Int32`, `Int64`, `Float8`, `Float16`, `Float32`, `Float64`, `String`
- **Type Aliases (Built-in)**: `Int` (alias for `Int64`), `Float` (alias for `Float64`)
- **Collections**: `List[T]`, `Dict[K, V]`, `Set[T]`
- **Built-in Enums**: `Option<T>`, `Result<T, E>`
- **Custom Type Aliases**: `type UserID = String;` (interchangeable with underlying type)
- **Newtypes**: `newtype DocumentID = String;` (distinct type at compile-time, same runtime representation)
- **Numeric Literals**:
  - Support underscores for readability (e.g., `1_000_000`, `3.141_592_653`)
  - Typed suffixes for explicit types: `i8`, `i16`, `i32`, `i64`, `f8`, `f16`, `f32`, `f64`
  - Examples: `0i8`, `127i8`, `1000i64`, `3.14f32`, `2.718f64`
  - Default types: integers default to `Int32`, floats default to `Float64` (when no suffix provided)

### Naming Conventions (Enforced at Compile-Time)
- **snake_case**: Variables, functions, parameters, module names, field names
- **TitleCase**: Types, classes, enums, enum variants, type aliases, newtypes, type parameters

### Visibility System
- **Private by Default**: All class members and module items are private unless explicitly marked `pub`
- **Class Members**: Fields and methods are private to the class by default
- **Module Exports**: Functions, classes, enums, types are private to the module by default
- **Explicit Public**: Use `pub` keyword to make items accessible from outside
- **Compile-Time Enforcement**: Visibility violations are caught during type checking

### Object-Oriented Programming
- **Classes**: Field declarations with `let`/`var` mutability
- **Default Constructors**: Classes without explicit `init` get auto-generated constructors
- **Inheritance**: `class Dog : Animal` with virtual methods
- **Polymorphism**: Safe upcasting, vtable-based dynamic dispatch
- **Generics**: `class Container<T>`, `fn identity<T>(value: T) -> T`

### Pattern Matching
- **Enums**: Unit variants, data variants, multi-field variants
- **Match Expressions**: Exhaustiveness checking, pattern binding
- **Example**: `match status { Status::Success -> 1, Status::Error(code) -> code }`

### Function Calls
- **Named Arguments Required**: All function, method, and constructor calls must use explicit named arguments
- **Format**: `function_name(param1 = value1, param2 = value2)`
- **Benefits**: Prevents argument order mistakes, improves code clarity and self-documentation
- **Example**: `add(x = 5, y = 3)` instead of `add(5, 3)`
- **Default Arguments**: Parameters can have default values: `fn add(x: Int32, y: Int32 = 10) -> Int32`
- **Omitting Defaults**: Call with fewer arguments: `add(x = 5)` uses default for `y`
- **Works With**: Functions, methods, and constructors all support default arguments

### Control Flow
- **If-Statements**: `if (condition) { ... } else if (condition2) { ... } else { ... }`
- **If-Expressions**: `let max: Int32 = if (x > y) { x } else if (x == y) { x } else { y }`
- **Range Loops**: `for (i: Int32 in 0..10)` (exclusive), `for (i: Int32 in 0..=10)` (inclusive)
- **For-Each**: `for (item: Type in array)` works with arrays and custom classes (type annotation required)

### Type Casting
- **Numeric Casting**: `cast(value = expr, target = Type)` converts between numeric types
- **Float to Int**: Truncates towards zero (e.g., `cast(value = 3.7, target = Int32)` → `3`)
- **Int to Float**: Converts with appropriate precision for target type
- **Int to Int**: Wrapping behavior on overflow (two's complement)
- **Example**: `let z: Float32 = x + cast(value = y, target = Float32)`

### Networking (TCP)
- **Built-in Functions**: All networking functions return `Result<T, String>` for error handling
- **TCP Server**:
  - `tcp_listen(host: String, port: Int32) -> Result<Int32, String>` - Create and bind listener
  - `tcp_accept(listener: Int32) -> Result<Int32, String>` - Accept incoming connection
- **TCP Client**:
  - `tcp_connect(host: String, port: Int32) -> Result<Int32, String>` - Connect to server
- **I/O Operations**:
  - `tcp_read(socket: Int32, max_bytes: Int32) -> Result<String, String>` - Read from socket
  - `tcp_write(socket: Int32, data: String) -> Result<Int32, String>` - Write to socket (returns bytes written)
  - `tcp_close(socket: Int32) -> Result<Bool, String>` - Close socket
- **File Descriptors**: Sockets are represented as `Int32` file descriptors
- **Error Handling**: Use pattern matching on Result to handle success/failure
- **Future**: UDP, non-blocking I/O, and higher-level abstractions can be built in Plat stdlib

### File System Operations
- **Built-in Functions**: All file functions return `Result<T, String>` for error handling (except simple predicates)
- **Core File I/O**:
  - `file_open(path: String, mode: String) -> Result<Int32, String>` - Open file with mode ("r", "w", "a", "r+", "w+", "a+")
  - `file_read(fd: Int32, max_bytes: Int32) -> Result<String, String>` - Read UTF-8 text from file
  - `file_write(fd: Int32, data: String) -> Result<Int32, String>` - Write text to file (returns bytes written)
  - `file_close(fd: Int32) -> Result<Bool, String>` - Close file descriptor
- **Binary File I/O**:
  - `file_read_binary(fd: Int32, max_bytes: Int32) -> Result<List[Int8], String>` - Read raw bytes
  - `file_write_binary(fd: Int32, data: List[Int8]) -> Result<Int32, String>` - Write raw bytes
- **File Metadata**:
  - `file_exists(path: String) -> Bool` - Check if file/directory exists
  - `file_size(path: String) -> Result<Int64, String>` - Get file size in bytes
  - `file_is_dir(path: String) -> Bool` - Check if path is a directory
  - `file_is_symlink(path: String) -> Bool` - Check if path is a symbolic link
- **File Operations**:
  - `file_delete(path: String) -> Result<Bool, String>` - Delete a file
  - `file_rename(old_path: String, new_path: String) -> Result<Bool, String>` - Rename/move a file
- **Directory Operations**:
  - `dir_create(path: String) -> Result<Bool, String>` - Create directory (parent must exist)
  - `dir_create_all(path: String) -> Result<Bool, String>` - Create directory with all parents
  - `dir_remove(path: String) -> Result<Bool, String>` - Remove empty directory
  - `dir_list(path: String) -> Result<String, String>` - List directory contents (newline-separated)
- **File Seeking**:
  - `file_seek(fd: Int32, offset: Int64, whence: Int32) -> Result<Int64, String>` - Seek to position (0=start, 1=current, 2=end)
  - `file_tell(fd: Int32) -> Result<Int64, String>` - Get current position
  - `file_rewind(fd: Int32) -> Result<Bool, String>` - Reset to start of file
- **File Permissions**:
  - `file_chmod(path: String, mode: Int32) -> Result<Bool, String>` - Change permissions (Unix mode bits)
  - `file_get_permissions(path: String) -> Result<Int32, String>` - Get permission bits
  - `file_modified_time(path: String) -> Result<Int64, String>` - Get last modified time (Unix epoch)
  - `file_created_time(path: String) -> Result<Int64, String>` - Get creation time (Unix epoch)
- **Symlink Operations**:
  - `symlink_create(target: String, link: String) -> Result<Bool, String>` - Create symbolic link
  - `symlink_read(path: String) -> Result<String, String>` - Read symlink target path
  - `symlink_delete(path: String) -> Result<Bool, String>` - Delete symlink (verifies it's actually a symlink)
- **File Descriptors**: Files use `Int32` file descriptors (start at 2000, separate from network FDs)
- **Platform Support**: Cross-platform with platform-specific handling where needed (Unix/Windows)

### Regular Expressions
- **Built-in Functions**: All regex functions use compiled regex handles for performance
- **Regex Compilation**:
  - `regex_compile(pattern: String) -> Result<Int32, String>` - Compile a regex pattern, returns handle ID
  - Pattern syntax follows Rust regex syntax (similar to PCRE)
  - Returns error with detailed message if pattern is invalid
- **Pattern Matching**:
  - `regex_is_match(regex_id: Int32, text: String) -> Bool` - Check if text matches pattern
  - Fast boolean check, doesn't extract match text
- **Finding Matches**:
  - `regex_find(regex_id: Int32, text: String) -> Option<String>` - Find first match
  - `regex_find_all(regex_id: Int32, text: String) -> List<String>` - Find all matches
  - Returns Option::None or empty List if no matches found
- **Text Replacement**:
  - `regex_replace(regex_id: Int32, text: String, replacement: String) -> String` - Replace first match
  - `regex_replace_all(regex_id: Int32, text: String, replacement: String) -> String` - Replace all matches
  - Returns modified string, or original if no matches
- **Text Splitting**:
  - `regex_split(regex_id: Int32, text: String) -> List<String>` - Split text by pattern
  - Returns list of parts between matches
- **Resource Management**:
  - **Automatic cleanup** via GC finalizers (no manual free() needed for stdlib Regex class)
  - Low-level API: `regex_free(regex_id: Int32) -> Result<Bool, String>` for handle-based usage
- **Regex Handles**: Compiled regexes are tracked by Int32 handle IDs (start at 1, increment)
- **Thread Safety**: Regex compilation and operations are thread-safe
- **Common Patterns**:
  - Numbers: `[0-9]+` or `\\d+`
  - Emails: `[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\\.[a-zA-Z]{2,}`
  - Word boundaries: `\\bword\\b`
  - Whitespace: `\\s+`

### Terminal Colors and Styles (std::term)
- **Simple API**: Functions for colored and styled terminal output using ANSI escape codes
- **Hex Escape Sequences**: Plat supports `\xHH` escape sequences (e.g., `\x1b` for ESC character)
- **Colors**:
  - `red(text: String) -> String` - Red text
  - `green(text: String) -> String` - Green text
  - `yellow(text: String) -> String` - Yellow text
  - `blue(text: String) -> String` - Blue text
  - `magenta(text: String) -> String` - Magenta text
  - `cyan(text: String) -> String` - Cyan text
  - `white(text: String) -> String` - White text
  - `black(text: String) -> String` - Black text
- **Bright Colors**:
  - `bright_red()`, `bright_green()`, `bright_yellow()`, `bright_blue()`, `bright_magenta()`, `bright_cyan()`, `bright_white()`
- **Styles**:
  - `bold(text: String) -> String` - Bold text
  - `dim(text: String) -> String` - Dimmed text
  - `italic(text: String) -> String` - Italic text
  - `underline(text: String) -> String` - Underlined text
  - `strikethrough(text: String) -> String` - Strikethrough text
- **Background Colors**:
  - `bg_red()`, `bg_green()`, `bg_yellow()`, `bg_blue()`, `bg_magenta()`, `bg_cyan()`, `bg_white()`, `bg_black()`
- **Utilities**:
  - `reset() -> String` - Reset all formatting
  - `clear() -> String` - Clear screen and move cursor to home
- **String Interpolation**: Works seamlessly with string interpolation
- **Composable**: Functions can be nested for combined effects

### Automatic Resource Management with GC Finalizers
- **Zero-Cost Abstraction**: Resource-wrapping classes (Regex, File, Socket) automatically clean up when garbage collected
- **How It Works**:
  - Compiler automatically registers finalizers during object construction
  - GC calls finalizer when object is about to be collected
  - Finalizer releases external resources (regex handles, file descriptors, sockets)
  - No manual `free()` calls needed in user code
- **Built-in Function**:
  - `plat_gc_collect() -> Unit` - Trigger garbage collection manually (for testing/debugging)
- **Supported Classes** (automatically registered):
  - `Regex` - Frees compiled regex handles from registry
  - Future: `File`, `Socket`, `Database`, etc.
- **Implementation**:
  - Uses Boehm GC's `GC_register_finalizer` API
  - Finalizers run in GC thread (must be thread-safe)
  - Idempotent cleanup (safe if called multiple times)
  - Only runs if resource not already manually freed
- **Benefits**:
  - Prevents resource leaks (no forgotten `free()` calls)
  - Simpler API (stdlib classes handle cleanup automatically)
  - Zero runtime overhead (finalizers only run during GC)

### Console I/O
- **Built-in Functions**:
  - `print(value: String) -> Unit` - Print a string to stdout with a newline
  - `print_no_newline(value: String) -> Unit` - Print a string to stdout without a newline
  - `flush_stdout() -> Unit` - Flush the stdout buffer
- **Use Cases**:
  - Progress bars and spinners (print without newline, then overwrite with `\r`)
  - Real-time status updates
  - Custom formatted output
- **ANSI Escape Sequences**: Plat supports `\xHH` escape sequences (e.g., `\x1b` for ESC)
  - `\r` - Carriage return (move cursor to start of line)
  - `\x1b[K` - Clear from cursor to end of line
  - `\x1b[2J\x1b[H` - Clear screen and move cursor to home
- **Example**:
  ```plat
  // Simple progress indicator
  print_no_newline(value = "Processing... ");
  flush_stdout();
  // ... do work ...
  print(value = "Done!");

  // Overwriting line (progress bar style)
  print_no_newline(value = "\r\x1b[KProgress: 50%");
  flush_stdout();
  ```

### Testing
- **Test Blocks**: `test test_block_name { ... }` groups related tests (snake_case identifier required)
- **Test Functions**: Functions starting with `test_` are automatically discovered and run
- **Assertions**: `assert(condition = expr)` or `assert(condition = expr, message = "...")`
- **Helper Functions**: Non-test functions in test blocks provide shared setup/fixtures
- **Lifecycle Hooks**: `before_each()` and `after_each()` for setup/teardown
  - `before_each()` returns a context value injected into each test
  - `after_each(ctx)` receives the context for cleanup
  - Both hooks are optional
- **Test Execution**: `plat test` compiles and runs all tests, reports results
- **Test Filtering**: Filter tests with `-f`/`--filter` flag (supports glob patterns, can be repeated)
  - `plat test -f query_tests` - Run all tests in `query_tests` block
  - `plat test -f "query_tests.test_select_*"` - Run specific tests with wildcards
  - `plat test -f database.* -f auth.*` - Multiple filters (runs tests matching any filter)
  - `plat test -f "*.test_insert"` - Match test name across all blocks
  - Three-level filtering: `module.test_block.test_function`
- **Continuous Testing**: All selected tests run to completion, even if some assertions fail
- **Statistics Reporting**: Final summary shows total tests, passed count, and failed count

### Benchmarking
- **Bench Blocks**: `bench bench_block_name { ... }` groups related benchmarks (snake_case identifier required)
- **Bench Functions**: Functions starting with `bench_` are automatically discovered and run
- **Automatic Timing**: Framework handles iteration loops and timing measurement
- **Statistical Output**: Reports mean, median, standard deviation for each benchmark
- **Helper Functions**: Non-bench functions in bench blocks provide shared setup/fixtures
- **Bench Execution**: `plat bench` compiles and runs all benchmarks, reports performance metrics
- **Warmup Phase**: Executes warmup iterations before measurement to stabilize JIT/cache
- **Adaptive Iterations**: Automatically adjusts iteration count based on execution time

### Module System
- **Module Declarations**: `mod database;` at top of file
- **Imports**: `use database;` for namespace imports
- **Qualified Access**: `database::connect()` for cross-module calls
- **Multi-file Modules**: Multiple files can share the same module name
- **Folder Structure**: Must match module path (e.g., `database/connection.plat` → `mod database;`)

---

## 🛠️ CLI Commands

```bash
plat run <file.plat>              # Compile and run a single file
plat run                          # Run main.plat in current directory
plat build <file.plat>            # Compile to executable
plat build                        # Compile all .plat files in project
plat test <file.plat>             # Run tests in a single file
plat test                         # Run all tests in project
plat test -f <pattern>            # Filter tests by pattern (glob syntax, repeatable)
plat bench <file.plat>            # Run benchmarks in a single file
plat bench                        # Run all benchmarks in project
plat fmt <file.plat>              # Format code with 2-space indentation
```

---

## 📦 Project Structure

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

## 🚀 Current Status

**✅ PRODUCTION READY:**
- Complete compiler pipeline (lexer → parser → HIR → codegen)
- String interpolation with expression evaluation
- Enums with pattern matching and exhaustiveness checking
- Generic collections (List, Dict, Set) with type safety
- Custom classes with OOP features
- Inheritance and polymorphism with vtables
- Generic functions with monomorphization
- Generic classes with full stdlib support (Queue<T>, Stack<T>)
- Range-based for loops
- If-expressions
- Module system with cross-module function calls
- Type aliases
- Newtypes (zero-cost distinct types)
- Full numeric type support (Int8, Int16, Int32, Int64, Float8, Float16, Float32, Float64)
- Typed numeric literals with suffixes (e.g., `0i8`, `127i8`, `3.14f32`) and underscores (e.g., `1_000_000`, `3.141_592_653`)
- String methods (17 built-in functions including parsing)
- Set methods (11 built-in operations)
- Dict methods (11 built-in operations)
- Naming convention enforcement (compile-time validation)
- Default constructors (auto-generated init methods)
- Named arguments (required for all function/method/constructor/print calls)
- Default arguments for functions, methods, and constructors
- Built-in test framework with automatic test discovery, assertions, runner, and filtering (glob patterns)
- Numeric type casting with cast() function (wrapping overflow, truncating float→int)
- **Result & Option integration:**
  - Collection indexing returns `Option<T>` for safe access
  - String parsing methods return `Result<T, String>` (parse_int, parse_int64, parse_float, parse_bool)
  - `?` operator for error propagation (basic support)
- **Visibility enforcement:**
  - Compile-time checking for field access (private by default)
  - Compile-time checking for method calls (private by default)
  - Compile-time checking for cross-module symbol access (functions, classes, enums)
  - Clear error messages for visibility violations
- **Beautiful error messages with Ariadne:**
  - Rich diagnostics with syntax highlighting and code snippets
  - Error codes (E001-E004) for common syntax errors
  - Helpful suggestions and "did you mean" for undefined symbols
  - Multi-label support showing related locations
  - Contextual help messages for fixing errors
- **TCP Networking:**
  - Built-in functions: tcp_listen, tcp_accept, tcp_connect, tcp_read, tcp_write, tcp_close
  - File descriptor-based API (Int32 sockets)
  - Result-based error handling for all network operations
  - Blocking I/O with DNS resolution support
- **File System Operations:**
  - Core I/O: file_open, file_read, file_write, file_close (text and binary modes)
  - File metadata: file_exists, file_size, file_is_dir, file_is_symlink
  - File operations: file_delete, file_rename
  - Directory operations: dir_create, dir_create_all, dir_remove, dir_list
  - File seeking: file_seek, file_tell, file_rewind
  - Permissions: file_chmod, file_get_permissions, file_modified_time, file_created_time
  - Symlinks: symlink_create, symlink_read, symlink_delete
  - File descriptor-based API (Int32 FDs starting at 2000)
  - Result-based error handling with platform-specific support
- **Regular Expressions:**
  - **Built-in Functions** (low-level handle-based API):
    - regex_compile: Compile patterns with detailed error messages
    - regex_is_match: Fast boolean pattern matching
    - regex_find: Find first match returning Option<String>
    - regex_find_all: Find all matches returning List<String>
    - regex_replace: Replace first occurrence
    - regex_replace_all: Replace all occurrences
    - regex_split: Split text by pattern
    - regex_free: Manual resource cleanup (only for low-level handle API)
    - Handle-based API (Int32 regex IDs)
    - Thread-safe operations
    - Rust regex syntax support (similar to PCRE)
  - **Object-Oriented Interface** (stdlib module std::regex):
    - `regex::Regex` class wrapping regex handles
    - `regex::regex_new(pattern: String) -> Result<Regex, String>` helper function
    - Methods: `is_match()`, `find()`, `find_all()`, `replace()`, `replace_all()`, `split()`
    - **Automatic cleanup** via GC finalizers (no manual free() needed)
    - See examples/regex_example.plat for usage
- **Automatic Resource Management:**
  - GC finalizers for zero-cost resource cleanup
  - Compiler automatically registers finalizers for resource-wrapping classes
  - Built-in function: `plat_gc_collect()` for manual GC triggering
  - Supported: Regex class (Future: File, Socket, Database)
- **Structured Concurrency:**
  - Green thread runtime with work-stealing scheduler
  - `concurrent {}` blocks with automatic scope cleanup
  - `spawn { ... }` for task creation (returns `Task<T>`)
  - `.await()` for blocking on task completion
  - **Fully Working**: Int32, Int64, Bool, Float32, Float64, List[T], Dict, Set
  - **Working**: String, classes, enums
  - Variable capture in spawn closures (automatic context passing)
  - Thread-safe task handles with condition variables (no busy-wait)
  - Return type inference via symbol table lookup (works for all function calls)
- **Parallel Iteration:**
  - `List<T>.chunk(num_chunks: Int32) -> List<List<T>>` method for splitting lists
  - **STATUS**: Fully working with spawn blocks returning List[T]
  - Foundation for future `parallel_for_each()` and `parallel_map()` syntactic sugar
  - See test files: `test_chunk_option.plat`, `test_chunk_int.plat`, `test_task_list_literal.plat`

- **Console I/O:**
  - `print_no_newline(value: String)` for output without newline
  - `flush_stdout()` for flushing stdout buffer
  - Support for ANSI escape sequences (`\r`, `\x1b[K`, etc.)
  - Enables progress bars, spinners, and dynamic console output

**📋 TODO (High Priority):**

**📋 TODO (Stretch Goals):**
- [ ] Add Never type to HIR and make it compatible with all types in match arms
- [ ] Generic constraints (`T: Display`)
- [ ] Complete `?` operator implementation with proper early returns
- [ ] `if let` pattern matching
- [ ] Main function Result/Option return types (codegen support)
- [ ] unwrap(), unwrap_or(), expect() methods for Result/Option (type checking done, runtime blocked by Never type)
- [ ] Syntactic sugar for parallel iteration: `parallel_for_each()`, `parallel_map()`, `parallel_reduce()`

---

## 📝 Quick Reference

### Visibility Examples

**Class with Public and Private Members:**
```plat
class BankAccount {
  // Private fields (default)
  let account_number: String;
  let balance: Int32;

  // Public field
  pub let owner_name: String;

  // Private helper method
  fn validate_transaction(amount: Int32) -> Bool {
    return amount <= self.balance;
  }

  // Public methods
  pub fn get_balance() -> Int32 {
    return self.balance;
  }

  pub fn deposit(amount: Int32) -> Bool {
    if (self.validate_transaction(amount = amount)) {
      return true;
    } else {
      return false;
    }
  }
}

fn main() -> Int32 {
  let account: BankAccount = BankAccount.init(
    account_number = "12345",
    balance = 1000,
    owner_name = "Alice"
  );

  // ✅ OK: owner_name is public
  print(value = account.owner_name);

  // ✅ OK: get_balance is public
  let bal: Int32 = account.get_balance();

  // ❌ ERROR: balance is private
  // print(value = account.balance);

  // ❌ ERROR: validate_transaction is private
  // let valid: Bool = account.validate_transaction(amount = 50);

  return 0;
}
```

**Module with Public API:**
```plat
// database.plat
mod database;

// Private helper function
fn validate_connection_string(conn: String) -> Bool {
  return conn.length() > 0;
}

// Public API
pub fn connect(conn_string: String) -> Bool {
  return validate_connection_string(conn = conn_string);
}

pub class Connection {
  // Private internal state
  let socket_fd: Int32;

  // Public status field
  pub let is_connected: Bool;

  // Public method
  pub fn close() -> Bool {
    return true;
  }
}

// main.plat
use database;

fn main() -> Int32 {
  // ✅ OK: connect is public
  let connected: Bool = database::connect(conn_string = "localhost");

  // ✅ OK: Connection is public
  let conn: database::Connection = database::Connection.init(socket_fd = 42, is_connected = true);

  // ✅ OK: is_connected is public
  print(value = "Connected: ${conn.is_connected}");

  // ❌ ERROR: validate_connection_string is private
  // let valid: Bool = database::validate_connection_string(conn = "test");

  // ❌ ERROR: socket_fd is private
  // print(value = conn.socket_fd);

  return 0;
}
```

### Class Definition
```plat
// With explicit init
class Point {
  let x: Int32;
  var name: String;

  init(x: Int32, name: String) -> Point {
    self.x = x;
    self.name = name;
    return self;
  }

  fn get_x() -> Int32 {
    return self.x;
  }
}

// With default init (auto-generated)
class Point {
  let x: Int32;
  let y: Int32;
}

fn main() -> Int32 {
  let p: Point = Point.init(x = 10, y = 20);  // Constructor call with type annotation
  print(value = "Point created!");  // Named argument required
  return p.x;
}
```

### Enum with Pattern Matching
```plat
enum Status {
  Success,
  Warning(Int32),
  Error(Int32)
}

fn main() -> Int32 {
  let status: Status = Status::Warning(field0 = 42);
  let code: Int32 = match status {
    Status::Success -> 0,
    Status::Warning(x: Int32) -> x + 100,
    Status::Error(x: Int32) -> x + 200
  };
  return code;
}
```

### Generic Function
```plat
fn identity<T>(value: T) -> T {
  return value;
}

fn main() -> Int32 {
  let x: Int32 = identity(value = 10);
  let name: String = identity(value = "hello");
  return x;
}
```

### If-Statements and If-Expressions with Else If
```plat
// If-statement with else if
fn test_grade(score: Int32) -> String {
  if (score >= 90) {
    return "A";
  } else if (score >= 80) {
    return "B";
  } else if (score >= 70) {
    return "C";
  } else if (score >= 60) {
    return "D";
  } else {
    return "F";
  }
}

fn main() -> Int32 {
  let grade: String = test_grade(score = 85);
  print(value = "Grade: ${grade}");  // Grade: B

  // If-expression with else if
  let status: String = if (grade == "A") {
    "Excellent"
  } else if (grade == "B") {
    "Good"
  } else if (grade == "C") {
    "Average"
  } else {
    "Needs improvement"
  };

  print(value = "Status: ${status}");  // Status: Good

  return 0;
}
```

### Default Arguments
```plat
// Function with defaults
fn add(x: Int32, y: Int32 = 5, z: Int32 = 10) -> Int32 {
  return x + y + z;
}

// Class with default constructor and method
class Point {
  let x: Int32;
  let y: Int32;

  init(x: Int32 = 0, y: Int32 = 0) -> Point {
    self.x = x;
    self.y = y;
    return self;
  }

  fn distance(other_x: Int32 = 0, other_y: Int32 = 0) -> Int32 {
    let dx: Int32 = self.x - other_x;
    let dy: Int32 = self.y - other_y;
    return (dx * dx) + (dy * dy);
  }
}

fn main() -> Int32 {
  // Call with all arguments
  let sum1: Int32 = add(x = 1, y = 2, z = 3);  // 6

  // Call with some defaults
  let sum2: Int32 = add(x = 1, y = 2);  // 1 + 2 + 10 = 13

  // Call with all defaults
  let sum3: Int32 = add(x = 1);  // 1 + 5 + 10 = 16

  // Constructor with defaults
  let p1: Point = Point.init(x = 3, y = 4);
  let p2: Point = Point.init(x = 3);  // y defaults to 0
  let p3: Point = Point.init();  // Both default to 0

  // Method with defaults
  let dist: Int32 = p1.distance();  // Distance from origin

  return 0;
}
```

### Module System
```plat
// math.plat
mod math;

fn add(a: Int32, b: Int32) -> Int32 {
  return a + b;
}

// main.plat
use math;

fn main() -> Int32 {
  return math::add(a = 5, b = 10);
}
```

### Newtypes
```plat
// Type aliases: interchangeable with underlying type
type Username = String;

// Newtypes: distinct type at compile-time, zero runtime overhead
newtype DocumentID = String;
newtype UserID = String;

fn process_user(id: UserID) -> Int32 {
  return 42;
}

fn main() -> Int32 {
  // ✅ Type alias works with raw string
  let name: Username = "john";

  // ❌ Newtype ERROR: cannot assign String to UserID
  // let user: UserID = "user123";

  // ❌ Newtype ERROR: DocumentID != UserID
  // let doc: DocumentID = user;

  return 0;
}
```

### Typed Numeric Literals
```plat
fn main() -> Int32 {
  // Explicit integer types with suffix
  let byte_value: Int8 = 127i8;
  let short_value: Int16 = 32767i16;
  let int_value: Int32 = 2147483647i32;
  let long_value: Int64 = 9223372036854775807i64;

  // Explicit float types with suffix
  let small_float: Float32 = 3.14f32;
  let large_float: Float64 = 2.718281828f64;

  // Without suffix: defaults to Int32 for integers, Float64 for floats
  let default_int: Int32 = 42;        // defaults to Int32
  let default_float: Float64 = 3.14;  // defaults to Float64

  // Underscores for readability (work with or without suffix)
  let million: Int64 = 1_000_000i64;
  let pi: Float32 = 3.141_592_653f32;

  // Use case: Creating List[Int8] for binary data
  let binary_data: List[Int8] = [0i8, 1i8, 127i8, -128i8];
  print(value = "Binary data has ${binary_data.length()} bytes");

  return 0;
}
```

### Testing
```plat
class Point {
  let x: Int32;
  let y: Int32;

  fn add(other: Point) -> Point {
    return Point.init(x = self.x + other.x, y = self.y + other.y);
  }

  fn magnitude() -> Int32 {
    return (self.x * self.x) + (self.y * self.y);
  }
}

test point_operations {
  fn test_addition() {
    let p1: Point = Point.init(x = 1, y = 2);
    let p2: Point = Point.init(x = 2, y = 4);
    let p3: Point = p1.add(other = p2);
    assert(condition = p3.x == 3, message = "X coordinate should be 3");
    assert(condition = p3.y == 6, message = "Y coordinate should be 6");
  }

  fn test_magnitude() {
    let p: Point = Point.init(x = 3, y = 4);
    assert(condition = p.magnitude() == 25, message = "3² + 4² = 25");
  }

  // Helper function (not a test, doesn't start with test_)
  fn create_origin() -> Point {
    return Point.init(x = 0, y = 0);
  }

  fn test_origin_magnitude() {
    let origin: Point = create_origin();
    assert(condition = origin.magnitude() == 0);
  }
}

// Testing with setup/teardown
class Connection {
  var is_open: Bool;

  fn close() {
    self.is_open = false;
  }
}

test database_operations {
  // Lifecycle hook: runs before each test, returns context
  fn before_each() -> Connection {
    let conn: Connection = Connection.init(is_open = true);
    return conn;
  }

  // Lifecycle hook: runs after each test, receives context
  fn after_each(ctx: Connection) {
    ctx.close();
  }

  // Context is automatically injected into test functions
  fn test_connection_starts_open(ctx: Connection) {
    assert(condition = ctx.is_open == true);
  }

  fn test_can_close_connection(ctx: Connection) {
    ctx.close();
    assert(condition = ctx.is_open == false);
  }
}

fn main() -> Int32 {
  let p: Point = Point.init(x = 5, y = 10);
  print(value = "Point created!");
  return 0;
}
```

**Running tests:**
```bash
$ plat test point.plat
Running tests...
✓ point operations::test_addition
✓ point operations::test_magnitude
✓ point operations::test_origin_magnitude
✓ database operations::test_connection_starts_open
✓ database operations::test_can_close_connection

5 tests, 5 passed, 0 failed
```

### Benchmarking
```plat
class Point {
  let x: Int32;
  let y: Int32;

  fn add(other: Point) -> Point {
    return Point.init(x = self.x + other.x, y = self.y + other.y);
  }

  fn magnitude() -> Int32 {
    return (self.x * self.x) + (self.y * self.y);
  }
}

bench point_operations {
  // Helper function (not a benchmark, doesn't start with bench_)
  fn create_test_point() -> Point {
    return Point.init(x = 42, y = 84);
  }

  fn bench_point_creation() {
    let p: Point = Point.init(x = 10, y = 20);
  }

  fn bench_point_addition() {
    let p1: Point = Point.init(x = 1, y = 2);
    let p2: Point = Point.init(x = 3, y = 4);
    let p3: Point = p1.add(other = p2);
  }

  fn bench_magnitude_calculation() {
    let p: Point = create_test_point();
    let mag: Int32 = p.magnitude();
  }
}

fn main() -> Int32 {
  let p: Point = Point.init(x = 5, y = 10);
  return 0;
}
```

**Running benchmarks:**
```bash
$ plat bench point.plat
Running benchmarks...

point_operations::bench_point_creation
  Iterations: 10,000,000
  Mean: 125ns
  Median: 120ns
  Std Dev: 15ns

point_operations::bench_point_addition
  Iterations: 10,000,000
  Mean: 245ns
  Median: 240ns
  Std Dev: 22ns

point_operations::bench_magnitude_calculation
  Iterations: 10,000,000
  Mean: 180ns
  Median: 175ns
  Std Dev: 18ns

3 benchmarks completed
```

### Parallel Iteration with chunk()

The `chunk()` method splits a list into roughly equal-sized sub-lists for parallel processing:

```plat
fn main() -> Int32 {
  let numbers: List[Int32] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

  // Split into 4 chunks for parallel processing
  let chunks: List[List[Int32]] = numbers.chunk(num_chunks = 4);

  // Each chunk can be processed in parallel using concurrent/spawn
  let chunk_num: Int32 = 0;
  for (chunk: List[Int32] in chunks) {
    print(value = "Chunk ${chunk_num} has ${chunk.length()} elements");
    chunk_num = chunk_num + 1;
  }

  return 0;
}
```

**Output:**
```
Chunk 0 has 3 elements
Chunk 1 has 3 elements
Chunk 2 has 3 elements
Chunk 3 has 3 elements
```

**✅ FULLY WORKING:**
Parallel iteration with `chunk()` + `spawn` is now fully functional!
- The `Task<List[T]>` bug has been fixed via symbol table integration
- All patterns work: `chunk()` → extract from Option → capture in spawn → await
- Works with all types: Int32, Int64, Bool, Float, List[T], Dict, Set, String, classes, enums

**Test Files** (demonstrating working parallel iteration):
- `test_task_list_literal.plat` - List created inside spawn ✅
- `test_task_func_call.plat` - Calling function that returns List ✅
- `test_task_capture_param.plat` - Captured List passed to function ✅
- `test_chunk_option.plat` - chunk() → Option extract → capture → spawn ✅
- `test_chunk_int.plat` - Same pattern with Int32 return ✅

**Use with concurrent/spawn for parallel processing:**
- Iterate over chunks and spawn a task for each chunk
- Each task processes its chunk independently
- Use `.await()` to collect results
- Example:
  ```plat
  let numbers: List[Int32] = [1, 2, 3, 4, 5, 6, 7, 8];
  let chunks: List[List[Int32]] = numbers.chunk(num_chunks = 4);

  concurrent {
    let tasks: List[Task<List[Int32]>> = [];
    for (chunk: List[Int32] in chunks) {
      let task: Task<List[Int32]> = spawn {
        return process_chunk(chunk = chunk);
      };
      tasks.push(value = task);
    }

    for (task: Task<List[Int32]] in tasks) {
      let result: List[Int32] = task.await();
      // Process results...
    }
  }
  ```

**Future:** Syntactic sugar for `parallel_for_each()` and `parallel_map()` will provide a more ergonomic API for parallel iteration.

### Result & Option for Safe Error Handling

**String Parsing:**
```plat
fn main() -> Int32 {
  let input: String = "42";
  let result: Result<Int32, String> = input.parse_int();

  let value: Int32 = match result {
    Result::Ok(num: Int32) -> num,
    Result::Err(msg: String) -> {
      print(value = msg);
      return 1;
    }
  };

  print(value = "Parsed number: ${value}");
  return 0;
}
```

**Safe Collection Indexing:**
```plat
fn main() -> Int32 {
  let numbers: List[Int32] = [10, 20, 30];
  let maybe_value: Option<Int32> = numbers[5];  // Returns Option, not panic!

  let result: Int32 = match maybe_value {
    Option::Some(val: Int32) -> val,
    Option::None -> {
      print(value = "Index out of bounds!");
      return 1;
    }
  };

  print(value = "Value: ${result}");
  return 0;
}
```

**Error Propagation with ? Operator (Basic):**
```plat
fn parse_and_double(s: String) -> Result<Int32, String> {
  let num: Int32 = s.parse_int()?;  // Propagates error if parsing fails
  return Result::Ok(field0 = num * 2);
}

fn main() -> Int32 {
  let result: Result<Int32, String> = parse_and_double(s = "21");

  match result {
    Result::Ok(val: Int32) -> print(value = "Result: ${val}"),
    Result::Err(err: String) -> print(value = "Error: ${err}")
  };

  return 0;
}
```

**All Parsing Methods:**
- `parse_int() -> Result<Int32, String>` - Parse to 32-bit integer
- `parse_int64() -> Result<Int64, String>` - Parse to 64-bit integer
- `parse_float() -> Result<Float64, String>` - Parse to 64-bit float
- `parse_bool() -> Result<Bool, String>` - Parse "true" or "false"

**TCP Networking with Result:**
```plat
fn main() -> Int32 {
  // Connect to server
  let socket_result: Result<Int32, String> = tcp_connect(host = "127.0.0.1", port = 8080);

  let socket: Int32 = match socket_result {
    Result::Ok(fd: Int32) -> fd,
    Result::Err(err: String) -> {
      print(value = "Connection failed: ${err}");
      return 1;
    }
  };

  // Send message
  let write_result: Result<Int32, String> = tcp_write(socket = socket, data = "Hello, server!");

  match write_result {
    Result::Ok(bytes: Int32) -> print(value = "Sent ${bytes} bytes"),
    Result::Err(err: String) -> print(value = "Send failed: ${err}")
  };

  // Read response
  let read_result: Result<String, String> = tcp_read(socket = socket, max_bytes = 1024);

  match read_result {
    Result::Ok(msg: String) -> print(value = "Received: ${msg}"),
    Result::Err(err: String) -> print(value = "Read failed: ${err}")
  };

  // Close connection
  let close_result: Result<Bool, String> = tcp_close(socket = socket);

  return 0;
}
```

**File System Operations with Result:**
```plat
fn main() -> Int32 {
  // Write to a file
  let file_result: Result<Int32, String> = file_open(path = "data.txt", mode = "w");

  let fd: Int32 = match file_result {
    Result::Ok(descriptor: Int32) -> descriptor,
    Result::Err(err: String) -> {
      print(value = "Failed to open file: ${err}");
      return 1;
    }
  };

  let write_result: Result<Int32, String> = file_write(fd = fd, data = "Hello, file system!");

  match write_result {
    Result::Ok(bytes: Int32) -> print(value = "Wrote ${bytes} bytes"),
    Result::Err(err: String) -> print(value = "Write failed: ${err}")
  };

  let close_result: Result<Bool, String> = file_close(fd = fd);

  // Read from the file
  let read_fd_result: Result<Int32, String> = file_open(path = "data.txt", mode = "r");

  let read_fd: Int32 = match read_fd_result {
    Result::Ok(descriptor: Int32) -> descriptor,
    Result::Err(err: String) -> {
      print(value = "Failed to open file: ${err}");
      return 1;
    }
  };

  let read_result: Result<String, String> = file_read(fd = read_fd, max_bytes = 1024);

  match read_result {
    Result::Ok(content: String) -> print(value = "Read: ${content}"),
    Result::Err(err: String) -> print(value = "Read failed: ${err}")
  };

  let close_read: Result<Bool, String> = file_close(fd = read_fd);

  // Check file metadata
  if (file_exists(path = "data.txt")) {
    let size_result: Result<Int64, String> = file_size(path = "data.txt");
    match size_result {
      Result::Ok(size: Int64) -> print(value = "File size: ${size} bytes"),
      Result::Err(err: String) -> print(value = "Size check failed: ${err}")
    };
  }

  // Binary file operations
  let binary_data: List[Int8] = [0i8, 1i8, 2i8, 3i8, 255i8];
  let bin_fd_result: Result<Int32, String> = file_open(path = "binary.dat", mode = "w");

  let bin_fd: Int32 = match bin_fd_result {
    Result::Ok(descriptor: Int32) -> descriptor,
    Result::Err(err: String) -> -1
  };

  if (bin_fd >= 0) {
    let bin_write: Result<Int32, String> = file_write_binary(fd = bin_fd, data = binary_data);
    let bin_close: Result<Bool, String> = file_close(fd = bin_fd);
  }

  return 0;
}
```

**Regular Expressions (Low-Level Handle API):**
```plat
fn main() -> Int32 {
  // Compile a regex pattern
  let compile_result: Result<Int32, String> = regex_compile(pattern = "[0-9]+");

  var regex_id: Int32 = 0;

  match compile_result {
    Result::Ok(id: Int32) -> {
      print(value = "Regex compiled successfully");
      regex_id = id;
    },
    Result::Err(err: String) -> {
      print(value = "Compilation failed: ${err}");
      return 1;
    }
  };

  // Check if text matches pattern
  let has_numbers: Bool = regex_is_match(regex_id = regex_id, text = "hello 123 world");
  if (has_numbers) {
    print(value = "Text contains numbers");
  }

  // Find first match
  let find_result: Option<String> = regex_find(regex_id = regex_id, text = "abc 456 def");
  match find_result {
    Option::Some(found: String) -> print(value = "Found: ${found}"),
    Option::None -> print(value = "No match found")
  };

  // Find all matches
  let all_matches: List<String> = regex_find_all(regex_id = regex_id, text = "123 and 456 and 789");
  let count: Int32 = all_matches.length();
  print(value = "Found ${count} matches");

  // Replace first occurrence
  let replaced: String = regex_replace(regex_id = regex_id, text = "price: 100 or 200", replacement = "XXX");
  print(value = "After replace: ${replaced}");  // "price: XXX or 200"

  // Replace all occurrences
  let replaced_all: String = regex_replace_all(regex_id = regex_id, text = "price: 100 or 200", replacement = "XXX");
  print(value = "After replace_all: ${replaced_all}");  // "price: XXX or XXX"

  // Split by pattern
  let parts: List<String> = regex_split(regex_id = regex_id, text = "one123two456three");
  print(value = "Split into ${parts.length()} parts");  // 3 parts: ["one", "two", "three"]

  // Optional: Manual cleanup for low-level handle API
  // (stdlib Regex class handles this automatically via GC finalizers)
  let free_result: Result<Bool, String> = regex_free(regex_id = regex_id);

  return 0;
}
```

**Regular Expressions (Object-Oriented Interface - Recommended):**
```plat
use regex;

fn main() -> Int32 {
  // Create a Regex object (automatic cleanup via GC finalizers)
  let regex_result: Result<Regex, String> = regex::regex_new(pattern = "[0-9]+");

  var rx: Regex = match regex_result {
    Result::Ok(r: Regex) -> r,
    Result::Err(err: String) -> {
      print(value = "Compilation failed: ${err}");
      return 1;
    }
  };

  // Use the regex (same methods as low-level API)
  if (rx.is_match(text = "hello 123 world")) {
    print(value = "Text contains numbers");
  }

  let found: Option<String> = rx.find(text = "abc 456 def");
  let all: List<String> = rx.find_all(text = "123 and 456");
  let replaced: String = rx.replace(text = "price: 100", replacement = "XXX");

  // No manual free() needed! GC finalizer handles cleanup automatically
  return 0;
}
```

**Terminal Colors and Styles:**
```plat
use term;

fn main() -> Int32 {
  // Basic colors
  print(value = term::red(text = "Error: Something went wrong!"));
  print(value = term::green(text = "Success: Operation completed!"));
  print(value = term::yellow(text = "Warning: Check configuration"));
  print(value = term::blue(text = "Info: Processing data..."));

  // Bright colors for more vibrant output
  print(value = term::bright_green(text = "✓ All tests passed!"));
  print(value = term::bright_red(text = "✗ Test failed"));

  // Styles
  print(value = term::bold(text = "Important message"));
  print(value = term::italic(text = "Emphasized text"));
  print(value = term::underline(text = "Highlighted section"));
  print(value = term::dim(text = "Less important note"));

  // Background colors
  print(value = term::bg_red(text = " ERROR "));
  print(value = term::bg_green(text = " PASS "));

  // Works with string interpolation
  let status: String = "OK";
  let count: Int32 = 42;
  print(value = term::cyan(text = "Status: ${status}, Count: ${count}"));

  // Combine styles by nesting
  print(value = term::bold(text = term::red(text = "Critical Error!")));
  print(value = term::underline(text = term::blue(text = "Click here")));
  print(value = term::bg_yellow(text = term::black(text = " WARNING ")));

  return 0;
}
```

---

## 🔧 Development Principles

1. **TDD First**: Write failing tests, make them pass, refactor
2. **No Fake Wiring**: Never hard-code outputs to look correct
3. **Frequent Commits**: Commit after each green step
4. Update CLAUDE.md to maintain working knowledge of project. 
5. As you add features and make changes, make sure to always add helpful compiler error messages as we already have for existing functionality.  

---

For detailed implementation history and examples, see `CLAUDE_ARCHIVE.md`.
