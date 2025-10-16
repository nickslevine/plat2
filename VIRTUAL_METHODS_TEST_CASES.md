# Virtual Methods & Polymorphism: Working Examples & Test Cases

## Test Case 1: Basic Virtual Method (Expected to Work)

```plat
// File: test_virtual_basic.plat
class Animal {
  let name: String;

  init(name: String) -> Animal {
    self.name = name;
    return self;
  }

  virtual fn speak() -> String {
    return "Some sound";
  }
}

class Dog : Animal {
  override fn speak() -> String {
    return "Woof!";
  }
}

fn main() {
  let dog: Dog = Dog.init(name = "Rex");
  print(value = dog.speak());  // Should print "Woof!"
  
  let animal: Animal = Dog.init(name = "Spot");
  print(value = animal.speak());  // Should print "Woof!" (polymorphic call)
}
```

Status: **LIKELY WORKS** - Uses basic virtual/override, simple method call chain

---

## Test Case 2: Base Class Field with Polymorphic Calls (Risky)

```plat
// File: test_polymorphic_field.plat
class Formatter {
  virtual fn format(text: String) -> String {
    return text;
  }
}

class UpperFormatter : Formatter {
  override fn format(text: String) -> String {
    return text.to_upper();
  }
}

class Logger {
  var formatter: Formatter;  // Base class field holds derived instance
  
  init(formatter: Formatter) -> Logger {
    self.formatter = formatter;
    return self;
  }
  
  fn log(msg: String) {
    // Calls virtual method on base-typed field
    let formatted: String = self.formatter.format(text = msg);
    print(value = formatted);
  }
}

fn main() {
  let fmt: Formatter = UpperFormatter.init();
  let logger: Logger = Logger.init(formatter = fmt);
  logger.log(msg = "hello");  // Should print "HELLO"
}
```

Status: **UNKNOWN** - This is the pattern that was removed from logging module
- Parser: Likely OK
- HIR: Should track polymorphic types
- Codegen: Needs correct vtable lookup when calling method on field

Key Risk: When Logger calls `self.formatter.format()`, the codegen must:
1. Load the base-typed field (which holds derived instance)
2. Load the vtable pointer from it
3. Find the correct override method in the vtable
4. Call it with the derived instance

---

## Test Case 3: Multiple Virtual Methods (Intermediate Complexity)

```plat
// File: test_multi_virtual.plat
class Handler {
  virtual fn handle(msg: String) -> Bool {
    return true;
  }
  
  virtual fn close() {
    print(value = "Closing");
  }
}

class ConsoleHandler : Handler {
  override fn handle(msg: String) -> Bool {
    print(value = "Console: ${msg}");
    return true;
  }
  
  override fn close() {
    print(value = "Console closed");
  }
}

fn main() {
  let handler: Handler = ConsoleHandler.init();
  handler.handle(msg = "test");
  handler.close();
}
```

Status: **LIKELY WORKS** - Basic polymorphism with multiple methods

---

## Test Case 4: Deep Inheritance Chain (Known to Work)

```plat
// File: test_deep_inheritance.plat
class A {
  init() -> A {
    return self;
  }
  virtual fn method() -> String {
    return "A";
  }
}

class B : A {
  override fn method() -> String {
    return "B";
  }
}

class C : B {
  override fn method() -> String {
    return "C";
  }
}

fn main() {
  let a: A = C.init();
  print(value = a.method());  // Should print "C"
}
```

Status: **CONFIRMED WORKS** - Tested in HIR (test_polymorphic_assignment_transitive)

---

## Test Case 5: Collection of Polymorphic Objects (High Complexity)

```plat
// File: test_polymorphic_collection.plat
class Handler {
  virtual fn process(data: String) {
    print(value = "Base process");
  }
}

class ConsoleHandler : Handler {
  override fn process(data: String) {
    print(value = "Console: ${data}");
  }
}

class FileHandler : Handler {
  override fn process(data: String) {
    print(value = "File: ${data}");
  }
}

fn main() {
  let handlers: List[Handler] = [
    ConsoleHandler.init(),
    FileHandler.init()
  ];
  
  for (handler: Handler in handlers) {
    handler.process(data = "test");
  }
}
```

Status: **UNKNOWN** - Combines polymorphism with collections
- Risk: Collection type checking with derived instances
- Risk: Iteration over polymorphic list calling virtual methods

---

## Test Case 6: Virtual Method Calling Another Virtual Method (Chain)

```plat
// File: test_virtual_chain.plat
class Base {
  virtual fn method1() -> String {
    let result: String = self.method2();
    return "1:" + result;
  }
  
  virtual fn method2() -> String {
    return "base2";
  }
}

class Derived : Base {
  override fn method1() -> String {
    let result: String = self.method2();
    return "derived1:" + result;
  }
  
  override fn method2() -> String {
    return "derived2";
  }
}

fn main() {
  let base: Base = Derived.init();
  print(value = base.method1());
  // Should print "derived1:derived2"
  // Both method1 and method2 need to resolve to Derived implementations
}
```

Status: **RISKY** - Virtual method calling another virtual method on same object
- Requires correct vtable resolution in both calls
- If the first call incorrectly uses base class vtable, method2 won't resolve correctly

---

## Test Case 7: Result Type with Polymorphism (Logging Pattern)

```plat
// File: test_result_polymorphism.plat
class Handler {
  virtual fn emit(msg: String) -> Result<Bool, String> {
    return Result::Ok(field0 = true);
  }
}

class ConsoleHandler : Handler {
  override fn emit(msg: String) -> Result<Bool, String> {
    print(value = msg);
    return Result::Ok(field0 = true);
  }
}

fn main() {
  let handler: Handler = ConsoleHandler.init();
  let result: Result<Bool, String> = handler.emit(msg = "test");
  
  let success: Bool = match result {
    Result::Ok(val: Bool) -> val,
    Result::Err(err: String) -> false
  };
  
  print(value = "Success");
}
```

Status: **RISKY** - Combines Result types with polymorphism
- Pattern used extensively in original logging module
- Type checking of Result return type with polymorphic call

---

## Test Case 8: Parent Method Call with Super (Not Currently Supported)

```plat
// File: test_super_call.plat
// NOTE: This might not be implemented yet
class Parent {
  virtual fn process() -> String {
    return "parent";
  }
}

class Child : Parent {
  override fn process() -> String {
    // This syntax may not be supported
    let parent_result: String = super.process();
    return parent_result + ":child";
  }
}

fn main() {
  let child: Child = Child.init();
  print(value = child.process());
}
```

Status: **LIKELY NOT IMPLEMENTED** - No evidence of super method calls in codebase

---

## Recommended Testing Order

### Phase 1: Verify Basic Polymorphism (Should Pass)
1. Test Case 4: Deep Inheritance Chain (already tested in HIR)
2. Test Case 1: Basic Virtual Method
3. Test Case 3: Multiple Virtual Methods

### Phase 2: Test Real-World Patterns (May Fail)
4. Test Case 5: Polymorphic Collection
5. Test Case 2: Base Class Field with Virtual Calls
6. Test Case 7: Result Type with Polymorphism
7. Test Case 6: Virtual Method Chain

### Phase 3: Advanced Features (Likely Not Supported)
8. Test Case 8: Super Calls

---

## How to Run These Tests

Save each test case as a `.plat` file in the repo root:

```bash
# Test one
plat run test_virtual_basic.plat

# Or run all
plat build && plat run test_virtual_basic.plat
```

If any test fails, capture the error message:
```bash
plat run test_polymorphic_field.plat 2>&1 | tee error.log
```

Then examine:
- Parser errors: Look for "Parse error"
- Type checking errors: Look for "Type mismatch", "undefined"
- Codegen errors: Look for "LLVM", "code generation"
- Runtime errors: Look for crashes or wrong output

---

## Key Differences Between Test Cases

| Test | Feature | Complexity | Risk Level |
|------|---------|-----------|-----------|
| 1 | Basic virtual/override | Low | Low |
| 2 | Polymorphic field + virtual call | High | High |
| 3 | Multiple virtual methods | Low | Low |
| 4 | Deep inheritance | Medium | Low |
| 5 | Polymorphic collections | High | High |
| 6 | Virtual calling virtual | Medium | Medium |
| 7 | Result + polymorphism | High | High |
| 8 | Super calls | Medium | High |

---

## Most Likely Culprit for Logging Failure

Based on the code patterns in the original logging module, the most likely culprit is **Test Case 2** or **Test Case 7**:

1. **Base class field holding derived instances calling virtual methods on them**
   - LogHandler has `formatter: LogFormatter` field
   - ConsoleHandler.emit() calls `self.formatter.format()`

2. **Combination with Result types**
   - Virtual methods returning `Result<Bool, String>`
   - Multiple override implementations with same signature

If Test Case 2 works but Test Case 7 fails, the problem is specifically with Result types in polymorphic contexts.

If Test Case 2 fails, the problem is in vtable resolution for field method calls.

