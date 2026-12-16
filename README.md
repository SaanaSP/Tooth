# Tooth 🦷
Special thanks: Claudio 🫡 (did 90% of the work)

#### A two-way interop language with Python. Created out of Python being so ugly and needlessly restrictive.

## Key features
### Lambdas
I ♥ `lambda x: x + 1`
```
let even_squares = list(1..n).map i
    i^2
.filter it: it % 2 == 0
```
Blocks are marked by indents, __with implicit last expression return.__ 🤩

A colon can be used for single expressions on the same line, for example: `if cond: expr`
### Better class syntax
`def __init__(self, a, b, c): super()__init__(...); self.a = a...`

↓
```
class Dog(let breed: str, age, name) from Animal(age, name)
    frozen breed
    
    init
        age = age  //to trip the setter
    
    fn noise
        print("bark")
    
    set age(val)
        if val < 0: raise ValueError("Can't have a negative age")
        
    get dog_age: age * 7
```
No self needed (can if you want), values assigned from the constructor, no `super().__init__`
### Modules
Combines multiple files into one to aid organisation.
```
module geometry

class Polygon(let size: float)
```
```
module geometry

class Square(size) from Polygon(size)
    get area -> float: size ^ 2
```
Output:
```py
class Shape:
    def __init__(self, size: float):
        vars(self)["size"] = size


class Square(Shape):
    def __init__(self, size):
        super().__init__(size)

    @property
    def area(self) -> float:
        return self.size ** 2
```
### Any-fix
Allows custom infix, prefix, and postfix functions *and* operators.

`infix fn add2(a, b): a + b % 2`

```
postfix km(dist): Kilometres(dist)
let distance = 5 km
```
*[Operator syntax coming soon promise]*
### Singltons (properly)
class _typ; typ = _typ() 🥰
```
object Server from Listener
    let connections = []
    
    fn disconnect(addr) -> bool
        if addr in connections
            send(addr, 0)
            True
        else
            print(f"{addr} does not have a connection")
            False
```