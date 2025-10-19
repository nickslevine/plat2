## Next
## stdlib
  - break up crates/plat-lsp/src/backend.rs

  - No documentation comments (requires
  language-level feature)
  - Single-file only (no cross-module hover)
doc comments
add type inference
remove required argument. 

show parameter names and inferred types via lsp



autocomplete:

#### Known Limitations
- Single-file only (no cross-module completions yet)
- No local variable completions (only top-level symbols)
- No type-aware method completions (shows all methods, not filtered by type)
- No snippet expansions (e.g., `fn` → full function template)
- No documentation strings (language doesn't have doc comments yet)

#### Future Enhancements
- Cross-module symbol completion
- Local variable and parameter tracking
- Type-aware method filtering
- Snippet templates for common patterns
- Documentation from doc comments
- Import statement completions



## Tooling
LSP
  show where inherited methods come from
  fuzzy method search / autocomplete? 
Debugger. 
Linting

---

* ffi 
* class to_string default implementation
* automatic cli
* overflow / underflow handling
* struct (stack allocated?)?
* ✅ review gc (Phases 3 & 5: Conservative scanning works, optimization possible)
* functional programming, pipelines, lambda
* compliation speed
* plat cli niceties
  * spinner
  * ai docs
* vs code plugin 
* docs generation 
* docs convetions / parsing. 
  * include context-efficient ai doc format. 
* markdown parsing 
* tasks / todo support. 
* linter 
* syntax highlighting
* config 
* any module is automatically a cli
* first-class pandas, numpy, pytorch, matrix. platnum. 
* ffi
* incremental compilation and caching 
* revisit verbosity. type inference, etc. 
* docs
* plat by example / the plat book
* platitudes. 
* linting / suggestions - dead code, unused imports
* central package repository
* dependency management 
* revisit type inference and required argument names 
* language code reviews. 
* iterate on error messages
* comptime? 
* js transpilation? 
* get rid of int return codes. 
* unify dot and :: syntax? 
* dive into c api / ffi
* blas
* language spec
* implementation details spec
* pre/post-conditions
* concurrency / parallel utils
* building modules efficiently / incrementally (eg depedencies, std) 
* context management 
  * tool to allow ai tools to request specific language docs context efficiently. 
* change from True to true, etc? 
* todo/ not yet implemented declaration
* allow TDD - not yet implemented compilation?
* helpful compiler messages for structured concurrency. 
* binary sizes. 
* Error types. 
* fuzz testing, parameterized testing. 
* `plat add` 
* plat check without build for speed. 
* wasm compiler/interpreter for
* change return type of main. 
* refactor stdlib. 
* ai inference library
* unify syntax (generic type params vs square brackets for List[Int], etc)

* cli/tui framework
* :: vs . for members, methods, static methods, etc. 



## GC

  1. Primitive Arrays - Lists of Int32, Bool
  can also use atomic allocation (5-10% more
  gains)
  2. Incremental GC - Enable by default for
  smoother pause times
  3. Benchmark Suite - Once plat bench command
  is working, run full performance tests



  📝 Key Learning

  - Plat doesn't support blocks with multiple statements in match arms - only single expressions
  - Match patterns with early returns require careful structuring to avoid type checker confusion



module caching:
  The implementation uses the simpler object file caching
  approach (rather than HIR serialization), which provides
  immediate benefits with minimal complexity. This can be
  upgraded to HIR-level caching in the future if needed.


- Match with early returns requires two-step error checking pattern
only rebuild if file has changed

get rid of list and dict literals? 

cross-platform path class? 
  Note: There's still an issue with deeply nested generics like Pair<List[Int32], Option<String>>
  that requires further investigation, but standard multi-parameter generics are now fully
  functional!


-------
module caching - see todos
json parser syntax issue. 

 The JSON parser is 99% complete but has a syntax issue with mutable generic collections
  (var elements: List<JsonValue>) that needs investigation into Plat's type system rules.

please add a comprehensive random module to stdlib. It should have a clean object-oriented
design. feel free to add any primitives you need in rust. feel free to piggy-back off of rust
libraries.

sqlite

* caching
* double check finalizers for non-regex modules (each file descriptors, etc.)
make sure there are simple functions for tqdm, requests.get, etc. 



  Medium-term (most practical):

  Add syntactic sugar for parallel operations on
  built-in collections:
  // These work on List, Dict, Set without needing
  inheritance
  numbers.parallel_map(fn = process);
  data.parallel_for_each(fn = validate);
  results.parallel_reduce(init = 0, fn = sum);
  This gives you 90% of the value without forcing
  users into inheritance hierarchies.

