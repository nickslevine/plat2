# Plat Language Reference

Complete language reference for Plat. For development info, see CLAUDE.md.

---

## Type System

### Primitives
- `Bool` - Boolean values (true/false)
- `Int8`, `Int16`, `Int32`, `Int64` - Signed integers
- `Float8`, `Float16`, `Float32`, `Float64` - Floating point numbers
- `String` - UTF-8 strings

### Built-in Type Aliases
- `Int` → `Int64`
- `Float` → `Float64`

### Collections
- `List[T]` - Dynamic arrays
- `Dict[K, V]` - Key-value maps
- `Set[T]` - Unique value sets

### Built-in Enums
- `Option<T>` - Optional values (Some/None)
- `Result<T, E>` - Result types (Ok/Err)

### Custom Types
- **Type Aliases**: `type UserID = String;` (interchangeable with underlying type)
- **Newtypes**: `newtype DocumentID = String;` (distinct type at compile-time, same runtime representation)

### Numeric Literals
- Underscores for readability: `1_000_000`, `3.141_592_653`
- Typed suffixes: `i8`, `i16`, `i32`, `i64`, `f8`, `f16`, `f32`, `f64`
- Examples: `127i8`, `1000i64`, `3.14f32`, `2.718f64`
- Defaults: integers → `Int32`, floats → `Float64`

---

## Syntax & Semantics

### Naming Conventions (Enforced at Compile-Time)
- **snake_case**: variables, functions, parameters, module names, field names
- **TitleCase**: types, classes, enums, enum variants, type aliases, newtypes, type parameters

### Visibility
- **Private by Default**: All class members and module items are private unless marked `pub`
- Use `pub` keyword for public access
- Compile-time enforcement

### Function Calls
- **Named Arguments Required**: `function_name(param1 = value1, param2 = value2)`
- **Default Arguments**: `fn add(x: Int32, y: Int32 = 10) -> Int32`
- Works with functions, methods, and constructors

### Control Flow
- **If-Statements**: `if (condition) { ... } else if (...) { ... } else { ... }`
- **If-Expressions**: `let max: Int32 = if (x > y) { x } else { y }`
- **Range Loops**: `for (i: Int32 in 0..10)` (exclusive), `for (i: Int32 in 0..=10)` (inclusive)
- **For-Each**: `for (item: Type in array)` (type annotation required)

### Pattern Matching
```plat
enum Status {
  Success,
  Warning(Int32),
  Error(Int32)
}

let code: Int32 = match status {
  Status::Success -> 0,
  Status::Warning(x: Int32) -> x + 100,
  Status::Error(x: Int32) -> x + 200
};
```

### Type Casting
- **Numeric Casting**: `cast(value = expr, target = Type)`
- **Float to Int**: Truncates towards zero
- **Int to Int**: Wrapping overflow (two's complement)

---

## Object-Oriented Programming

### Classes
```plat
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
```

### Inheritance & Polymorphism
```plat
class Animal {
  let name: String;

  virtual fn make_sound() -> String {
    return "Some sound";
  }
}

class Dog : Animal {
  override fn make_sound() -> String {
    return "Woof!";
  }
}

let animal: Animal = Dog.init(name = "Buddy");  // Polymorphic assignment
```

### Generics
- **Generic Classes**: `class Container<T>`
- **Generic Functions**: `fn identity<T>(value: T) -> T`
- **Monomorphization**: Each concrete usage gets specialized version

---

## Built-in Functions

### Console I/O
- `print(value: String) -> Unit` - Print with newline
- `println(value: String) -> Unit` - Print to stdout with newline (alias for print)
- `eprintln(value: String) -> Unit` - Print to stderr with newline
- `print_no_newline(value: String) -> Unit` - Print without newline
- `flush_stdout() -> Unit` - Flush stdout buffer

### Networking (TCP)
All return `Result<T, String>` for error handling:
- `tcp_listen(host: String, port: Int32) -> Result<Int32, String>`
- `tcp_accept(listener: Int32) -> Result<Int32, String>`
- `tcp_connect(host: String, port: Int32) -> Result<Int32, String>`
- `tcp_read(socket: Int32, max_bytes: Int32) -> Result<String, String>`
- `tcp_write(socket: Int32, data: String) -> Result<Int32, String>`
- `tcp_close(socket: Int32) -> Result<Bool, String>`

### File System
All return `Result<T, String>` (except simple predicates):

**Core I/O:**
- `file_open(path: String, mode: String) -> Result<Int32, String>` - Modes: "r", "w", "a", "r+", "w+", "a+"
- `file_read(fd: Int32, max_bytes: Int32) -> Result<String, String>`
- `file_write(fd: Int32, data: String) -> Result<Int32, String>`
- `file_close(fd: Int32) -> Result<Bool, String>`

**Binary I/O:**
- `file_read_binary(fd: Int32, max_bytes: Int32) -> Result<List[Int8], String>`
- `file_write_binary(fd: Int32, data: List[Int8]) -> Result<Int32, String>`

**Metadata:**
- `file_exists(path: String) -> Bool`
- `file_size(path: String) -> Result<Int64, String>`
- `file_is_dir(path: String) -> Bool`
- `file_is_symlink(path: String) -> Bool`

**Operations:**
- `file_delete(path: String) -> Result<Bool, String>`
- `file_rename(old_path: String, new_path: String) -> Result<Bool, String>`
- `file_seek(fd: Int32, offset: Int64, whence: Int32) -> Result<Int64, String>` - whence: 0=start, 1=current, 2=end
- `file_tell(fd: Int32) -> Result<Int64, String>`
- `file_rewind(fd: Int32) -> Result<Bool, String>`

**Directories:**
- `dir_create(path: String) -> Result<Bool, String>`
- `dir_create_all(path: String) -> Result<Bool, String>`
- `dir_remove(path: String) -> Result<Bool, String>`
- `dir_list(path: String) -> Result<String, String>` - Returns newline-separated list

**Permissions:**
- `file_chmod(path: String, mode: Int32) -> Result<Bool, String>`
- `file_get_permissions(path: String) -> Result<Int32, String>`
- `file_modified_time(path: String) -> Result<Int64, String>` - Unix epoch
- `file_created_time(path: String) -> Result<Int64, String>` - Unix epoch

**Symlinks:**
- `symlink_create(target: String, link: String) -> Result<Bool, String>`
- `symlink_read(path: String) -> Result<String, String>`
- `symlink_delete(path: String) -> Result<Bool, String>`

### Regular Expressions
**Low-Level Handle API:**
- `regex_compile(pattern: String) -> Result<Int32, String>`
- `regex_is_match(regex_id: Int32, text: String) -> Bool`
- `regex_find(regex_id: Int32, text: String) -> Option<String>`
- `regex_find_all(regex_id: Int32, text: String) -> List<String>`
- `regex_replace(regex_id: Int32, text: String, replacement: String) -> String`
- `regex_replace_all(regex_id: Int32, text: String, replacement: String) -> String`
- `regex_split(regex_id: Int32, text: String) -> List<String>`
- `regex_free(regex_id: Int32) -> Result<Bool, String>` - Manual cleanup

**OOP Interface (Recommended):**
```plat
use regex;

let rx: Regex = regex::regex_new(pattern = "[0-9]+")?;
rx.is_match(text = "hello 123");  // Bool
rx.find(text = "abc 456");  // Option<String>
// Automatic cleanup via GC finalizers
```

### String Methods (19 methods)
- `length() -> Int32`
- `concat(other: String) -> String`
- `contains(substring: String) -> Bool`
- `starts_with(prefix: String) -> Bool`
- `ends_with(suffix: String) -> Bool`
- `trim() -> String`
- `trim_left() -> String`
- `trim_right() -> String`
- `to_upper() -> String` - Convert to uppercase
- `to_lower() -> String` - Convert to lowercase
- `replace(from: String, to: String) -> String`
- `replace_all(from: String, to: String) -> String`
- `split(delimiter: String) -> List<String>`
- `is_alpha() -> Bool`
- `is_numeric() -> Bool`
- `is_alphanumeric() -> Bool`
- `parse_int() -> Result<Int32, String>`
- `parse_int64() -> Result<Int64, String>`
- `parse_float() -> Result<Float64, String>`
- `parse_bool() -> Result<Bool, String>`

### Collection Methods

**List[T]:**
- `length() -> Int32`
- `push(value: T) -> Unit`
- `pop() -> Option<T>`
- `get(index: Int32) -> Option<T>`
- `chunk(num_chunks: Int32) -> List<List<T>>` - Split for parallel processing

**Dict[K, V]:**
- `get(key: K) -> Option<V>`
- `set(key: K, value: V) -> Unit`
- `remove(key: K) -> Option<V>`
- `has_key(key: K) -> Bool`
- `has_value(value: V) -> Bool`
- `keys() -> List<K>`
- `values() -> List<V>`
- `clear() -> Unit`
- `length() -> Int32`
- `merge(other: Dict[K, V]) -> Unit`
- `get_or(key: K, default: V) -> V`

**Set[T]:**
- `add(value: T) -> Unit`
- `remove(value: T) -> Bool`
- `contains(value: T) -> Bool`
- `clear() -> Unit`
- `length() -> Int32`
- `union(other: Set[T]) -> Set[T]`
- `intersection(other: Set[T]) -> Set[T]`
- `difference(other: Set[T]) -> Set[T]`
- `is_subset_of(other: Set[T]) -> Bool`
- `is_superset_of(other: Set[T]) -> Bool`
- `is_disjoint_from(other: Set[T]) -> Bool`

### Terminal Colors (std::term)
```plat
use term;

print(value = term::red(text = "Error!"));
print(value = term::green(text = "Success!"));
print(value = term::bold(text = term::blue(text = "Important")));
```

**Colors:** `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white`, `black`
**Bright:** `bright_red`, `bright_green`, etc.
**Styles:** `bold`, `dim`, `italic`, `underline`, `strikethrough`
**Background:** `bg_red`, `bg_green`, etc.
**Utilities:** `reset()`, `clear()`

### Logging (std::logging) ⚠️ Work in Progress

**NOTE:** The logging module is currently under development and not yet functional due to compiler limitations with complex class hierarchies and module parsing.

**Design Overview:**
- **Log Levels**: TRACE, DEBUG, INFO, WARN, ERROR, FATAL
- **Formatters**: PrettyFormatter (colored), JsonFormatter, CompactFormatter
- **Handlers**: ConsoleHandler, FileHandler (with rotation), BufferedHandler, MultiHandler, NullHandler
- **Features**: Structured logging with `Dict[String, String]`, context fields, level filtering, file rotation

**Planned API (OOP)**:
```plat
use std::logging;

// Create logger with handler
let formatter: std::logging::PrettyFormatter = std::logging::PrettyFormatter.init(...);
let handler: std::logging::ConsoleHandler = std::logging::ConsoleHandler.init(...);
let logger: std::logging::Logger = std::logging::Logger.init(...);
logger.add_handler(handler = handler);

// Log messages
logger.info(msg = "Application started");
logger.error(msg = "An error occurred");

// Structured logging
let fields: Dict[String, String] = Dict::new();
fields["user"] = "alice";
logger.info_with(msg = "User action", fields = fields);
```

**Status**: Implementation complete. All required built-in functions (`println`, `eprintln`, `to_upper`, `to_lower`) have been added to the compiler. Module awaiting compiler fixes for complex class hierarchies and polymorphism.

---

## Testing & Benchmarking

### Testing
```plat
test my_tests {
  fn before_each() -> Context {
    return setup();
  }

  fn after_each(ctx: Context) {
    cleanup(ctx = ctx);
  }

  fn test_something() {
    assert(condition = 1 + 1 == 2);
  }

  fn test_with_context(ctx: Context) {
    assert(condition = ctx.value == 42, message = "Expected 42");
  }
}
```

**Run:** `plat test` or `plat test -f pattern`

### Benchmarking
```plat
bench my_benchmarks {
  fn bench_something() {
    // Code to benchmark
  }
}
```

**Run:** `plat bench`

---

## Module System

```plat
// math.plat
mod math;

pub fn add(a: Int32, b: Int32) -> Int32 {
  return a + b;
}

// main.plat
use math;

fn main() -> Int32 {
  return math::add(a = 5, b = 10);
}
```

---

## Documentation Comments

Plat supports Rust-style documentation comments for all declarations.

### Syntax

```plat
/// Documentation for the item below
/// Multiple lines are concatenated
pub fn greet(name: String) -> String {
  return "Hello, ${name}!";
}

//! Module-level documentation
//! Describes the entire module/file
mod mymodule;
```

### What Can Be Documented

- Functions and methods
- Classes and fields
- Enums and variants
- Type aliases and newtypes
- Modules

### Example

```plat
//! This module provides string utilities

/// Reverses a string
/// Returns the reversed string
pub fn reverse(text: String) -> String {
  // Implementation...
}

/// A person with a name and age
pub class Person {
  /// The person's full name
  pub let name: String;

  /// The person's age in years
  pub var age: Int32;

  /// Creates a new person
  pub fn init(name: String, age: Int32) {
    self.name = name;
    self.age = age;
  }
}

/// Result status codes
pub enum Status {
  /// Operation succeeded
  Success,
  /// Operation failed
  Failure(String),
}
```

### Generating Documentation

```bash
plat doc                    # Generate docs for all .plat files (HTML)
plat doc main.plat          # Generate docs for specific file
plat doc --format markdown  # Generate Markdown instead of HTML
plat doc --output docs/     # Specify output directory
plat doc --open             # Generate and open in browser
```

Generated documentation includes:
- Formatted code signatures
- Documentation text for all items
- Navigation sidebar (HTML)
- Organized sections by item type

### Documentation Linting

The compiler automatically warns about:
- Missing documentation on public APIs
- Empty or very short documentation comments

```plat
pub fn foo() -> Int32 {  // Warning: missing documentation
  return 42;
}
```

Private items can omit documentation without warnings:
```plat
fn helper() -> Int32 {  // No warning - private function
  return 42;
}
```

---

## Concurrency

### Structured Concurrency
```plat
concurrent {
  let task: Task<Int32> = spawn {
    return heavy_computation();
  };

  let result: Int32 = task.await();
}
```

### Parallel Iteration
```plat
let numbers: List[Int32] = [1, 2, 3, 4, 5, 6, 7, 8];
let chunks: List[List[Int32]] = numbers.chunk(num_chunks = 4);

concurrent {
  let tasks: List<Task<List[Int32]>> = [];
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

### Synchronization Primitives (std::sync)

Plat provides thread-safe synchronization primitives for concurrent programming:

```plat
use std::sync;

// Mutex - Mutual exclusion lock
let counter: sync::MutexInt64 = sync::MutexInt64.new(value = 0i64);
concurrent {
  let task: Task<Void> = spawn {
    let guard: sync::MutexGuardInt64 = counter.lock();
    let val: Int64 = guard.get();
    guard.set(value = val + 1i64);
    guard.unlock();
  };
}

// Semaphore - Resource limiting
let limiter: sync::Semaphore = sync::Semaphore.new(permits = 10i64);
limiter.acquire();  // Blocks if no permits
// ... do work
limiter.release();

// Atomic operations - Lock-free counters
let requests: sync::AtomicInt64 = sync::AtomicInt64.new(value = 0i64);
let old: Int64 = requests.fetch_add(delta = 1i64);

// Barrier - Synchronization point
let barrier: sync::Barrier = sync::Barrier.new(count = 3i64);
concurrent {
  spawn { barrier.wait(); };  // All tasks wait here
  spawn { barrier.wait(); };
  spawn { barrier.wait(); };
}
```

**Available primitives:**
- **MutexInt64/Int32/Bool**: Protect shared mutable data
- **Semaphore**: Counting semaphore for resource management
- **AtomicInt64/Int32/Bool**: Lock-free atomic operations
- **Barrier**: Synchronization checkpoint for N tasks
- **CondVar**: Condition variables for wait/notify patterns

---

## Error Handling

### Option<T>
```plat
let maybe: Option<Int32> = numbers[5];
match maybe {
  Option::Some(val: Int32) -> print(value = "Found: ${val}"),
  Option::None -> print(value = "Not found")
};
```

### Result<T, E>
```plat
let result: Result<Int32, String> = "42".parse_int();
match result {
  Result::Ok(num: Int32) -> print(value = "Success: ${num}"),
  Result::Err(msg: String) -> print(value = "Error: ${msg}")
};
```

### ? Operator (Basic)
```plat
fn parse_and_double(s: String) -> Result<Int32, String> {
  let num: Int32 = s.parse_int()?;  // Early return on error
  return Result::Ok(field0 = num * 2);
}
```

---

## Resource Management

### GC Finalizers
- Classes like `Regex`, `File`, `Socket` automatically clean up via GC finalizers
- No manual `free()` calls needed
- Use `plat_gc_collect()` for manual GC triggering (testing only)

---

## CLI Commands

```bash
plat run <file.plat>      # Compile and run
plat run                  # Run main.plat
plat build <file.plat>    # Compile to executable
plat build                # Build all .plat files
plat test <file.plat>     # Run tests in file
plat test                 # Run all tests
plat test -f <pattern>    # Filter tests (glob patterns)
plat bench <file.plat>    # Run benchmarks in file
plat bench                # Run all benchmarks
plat fmt <file.plat>      # Format code (2-space indent)
plat doc <file.plat>      # Generate documentation for file
plat doc                  # Generate docs for all .plat files
plat doc --format md      # Generate Markdown instead of HTML
plat doc --output docs/   # Specify output directory
plat doc --open           # Generate HTML and open in browser
```
