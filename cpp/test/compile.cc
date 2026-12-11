// Compiles each form of a check, for the CI of this repository. It never runs.
#include "hilshare/run.h"

namespace {

struct Buffer {
  uint8_t value[16];
};

}  // namespace

int main() {
  Run run{};
  if (!start_run(run)) {
    return 0;
  }
  check(run, "integer", 1, [] { return 1; });
  check(run, "hexadecimal", Hexadecimal{1}, [] { return Hexadecimal{1}; },
        {.samples = 10, .budget = {.nucleo_f411re = 15}});
  check_with_setup(run, "setup", 0, [] { return Buffer{}; }, [](Buffer& buffer) { return int{buffer.value[0]}; });
  check_close(run, "float", 1.0f, 0.01f, [] { return 1.0f; });
  check_close(run, "double", 1.0, 0.01, [] { return 1.0; }, {.warm_up = 0});
  check_close_with_setup(run, "double_setup", 1.0, 0.01, [] { return Buffer{}; }, [](Buffer&) { return 1.0; });
  check(run, "keep", uint32_t{2}, [] {
    const uint32_t constant = 1;
    uint32_t variable = 1;
    float number = 1.0f;
    keep(constant);
    keep(variable);
    keep(number);
    return constant + variable + static_cast<uint32_t>(number) - 1;
  });
  finish_run(run);
  return 0;
}
