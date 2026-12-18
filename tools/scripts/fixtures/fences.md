# Fenced code in five languages

A benchmark page for `liska-tools view`: every block below needs its own
syntax rules, and all five are on the first screen of a 50-row terminal.

```rust
fn main() {
    let answer: u32 = 42;
    println!("the answer is {answer}");
}
```

```python
def greet(name: str) -> str:
    return f"hello, {name}"
```

```bash
set -euo pipefail
for f in *.md; do echo "$f"; done
```

```toml
[package]
name = "liska-tools"
version = "0.1.0"
```

```json
{ "name": "liska", "tools": ["view", "files", "git", "edit"] }
```

| Tool | Command |
|------|---------|
| Viewer | `liska view` |

End of fences.
