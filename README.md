# hilshare-run

The bit of code inside every [HILShare](https://hilshare.dev) app that runs your checks, times
them on the board, and prints the lines HILShare reads. One crate for Rust, one header for C++.

You don't need to add this yourself:
[template-rust](https://github.com/hilshare/template-rust) and
[template-cpp](https://github.com/hilshare/template-cpp) already have it. This page is the
reference.

## How a check runs

Each check runs its task once to warm up the caches, then 5 more times on the clock. `us` is the
mean of those 5, and every run has to give the expected answer. You can change both counts for
each check.

If your task changes its own input (an in-place FFT, encrypting a buffer in place), the second run
would get different input and fail. Give it a setup instead: setup makes a fresh input before each
run, off the clock.

The check line looks like this:

```
HILSHARE_CHECK name=crc32 status=PASS answer=414fa339 cycles=1297 us=12.97 overhead_us=15.55 samples=5 stack_bytes=512
```

`stack_bytes` is from the first run.

## Rust

```toml
hilshare-run = { git = "https://github.com/hilshare/run", tag = "v0.1.1" }
```

```rust
use hilshare_run::Hexadecimal;

hilshare_run::stack_size! {0x4000}

fn main() {
    let Some(mut run) = hilshare_run::start!(Console::writer()) else {
        return;
    };
    run.check("crc32")
        .expect(Hexadecimal(0x414F_A339), || Hexadecimal(crc32(black_box(TEXT))));
    run.finish();
}
```

| Call | What it does |
|---|---|
| `run.check(name)` | Starts a check |
| `.warm_up(runs)` | Untimed runs first. Default 1, and 0 gives you the cold time |
| `.samples(count)` | Timed runs. Default 5 |
| `.budget(budget)` | Fails the check if the mean is over the limit of this board |
| `.setup(\|\| input)` | A fresh input before each run, off the clock. The task gets `&mut` of it |
| `.expect(expected, task)` | Passes if every run returns `expected` |
| `.expect_close(expected, tolerance, task)` | The same for `f32` or `f64`, within `tolerance` |

Put `.setup()` last, right before `.expect`: it gives you a `SetupCheck`, which only has `.expect`
and `.expect_close`. So `run.check("fft").samples(10).budget(B).setup(make_input).expect(...)`
works, and `.setup(make_input).budget(B)` won't compile.

`stack_size!` goes in place of libtock's, and its size must match `--stack` in `build-tab.sh`.
`start!` reads the board from `HILSHARE_BOARD`, which `build-tab.sh` sets. The libtock-rs rev of
your app must be the same as the one in [`rust/Cargo.toml`](rust/Cargo.toml), which is
`b7f17591e43607474958ed7d117ba831e54e1017`. Two revs in one app give you two runtimes and a link
error.

## C++

Add a line to `fetch-dependencies.sh`, and the include path to your `Makefile`:

```sh
fetch run https://github.com/hilshare/run c4346c9d3b1128bd82eae878f8a0c3af446a4714
```

That's the commit of `v0.1.1`.

```make
override CPPFLAGS += -Ithird-party/run/cpp/include
```

```cpp
#include "hilshare/run.h"

int main() {
  Run run{};
  if (!start_run(run)) {
    return 0;
  }
  check(run, "crc32", Hexadecimal{0x414FA339}, [] {
    keep(text);
    return Hexadecimal{crc32(text, sizeof(text) - 1)};
  });
  finish_run(run);
  return 0;
}
```

| Call | Passes if |
|---|---|
| `check(run, name, expected, task, options)` | Every run returns `expected` |
| `check_close(run, name, expected, tolerance, task, options)` | Every run is within `tolerance`, for `float` or `double` |
| `check_with_setup(run, name, expected, setup, task, options)` | Like `check`, and `task` takes the input of `setup()` by reference |
| `check_close_with_setup(run, name, expected, tolerance, setup, task, options)` | Like `check_close`, with a setup |

`options` is optional: `{.warm_up = 1, .samples = 5, .budget = {.nucleo_f411re = 40}}`.
`keep(value)` stops the optimizer from working out your answer at build time. For your own answer
type, write a `format_answer` next to the type. The `Makefile` gives `HILSHARE_BOARD_<BOARD>`,
`HILSHARE_STACK_SIZE` and `HILSHARE_APP_VERSION`.

## Updating

Change the tag (Rust) or the commit (C++). The
[releases](https://github.com/hilshare/run/releases) say what changed.

## Licence

Apache License 2.0, in [LICENSE](LICENSE).
