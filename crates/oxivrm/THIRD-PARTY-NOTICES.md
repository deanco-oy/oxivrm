# Third-party notices

This crate is its own code in another language, but it was written after studying the project below, and follows its
behavior closely. Some parts are adapted from it. Its license asks that this notice stays with the code and with
programs built from it.

## three-vrm

From <https://github.com/pixiv/three-vrm>. The parts closest to it are:

- `src/material.rs`: how the materials of VRM 0.x avatars become those of VRM 1.0.
- `src/spring.rs` and `src/constraint.rs`: the basic step of a joint, collisions with its end, angle limits, and the
  constraints.
- `src/expression.rs`, `src/look_at.rs`, `src/humanoid.rs` and `src/animation.rs`: overrides, range maps, the
  normalized skeleton, and moving keys to it.

```text
Copyright (c) 2019-2026 pixiv Inc.

MIT License

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```
