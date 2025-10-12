## Next
GENERICS:
Note: There appears to be a separate issue where
  generic Queue methods aren't storing/retrieving
  values correctly (returning 0 instead of the
  expected values), but this is a bug in the Queue
  implementation itself, not related to the method
  resolution issue that was requested to be fixed.

Found the root cause! The issue is with List[T]
  indexing inside generic class methods. When
  accessing self.items[0] where items: List[T], it
  returns the wrong value.

cross module generics. 
get rid of type-specific collections


-------
module caching - see todos
json parser syntax issue. 

 The JSON parser is 99% complete but has a syntax issue with mutable generic collections
  (var elements: List<JsonValue>) that needs investigation into Plat's type system rules.


  Compiler Limitations Discovered:

  1. Self-referential types - Classes can't
  reference themselves in method return types
  (workaround: use .init() directly)
  2. Cross-class references - Methods can't return
  other same-module classes (workaround: use simple
  types like String)
  3. Cross-module class fields - Can't use other
  modules' classes as fields (workaround: store
  primitives like Int32)



## stdlib

* colored printing 
* logging package  
* json, etc
* caching
* cli/tui framework
* progress bar 
* serde etc. 
* regex
* random 
* datetime 
* env vars
* debugging 
* sqlite 
* ffi 
* networking
  * rate limiting, backoff, etc. 
* queue, async queue. 
* parallel loops


## Tooling
Syntax Highlighting
LSP
  show argument names
  show inferred types
  show where inherited methods come from
  fuzzy method search / autocomplete? 
Debugger. 
Linting

---

- Async/non-blocking file I/O - possibly implemented in stdlib? 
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
* LSP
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


cross-platform path class? 
