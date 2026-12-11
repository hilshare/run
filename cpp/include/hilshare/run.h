// The check code inside every HILShare app (https://hilshare.dev). You write the checks; this
// header runs each one a few times, times it with the cycle counter of the board, and prints the
// lines that HILShare reads. Include it from main.cc only.
//
// By default a check runs its task once to warm up the caches, then 5 more times on the clock.
// `us` is the mean of those 5, `min_cycles` and `max_cycles` are the fastest and the slowest,
// and every run has to give the expected answer. Each check first times 32 back-to-back counter
// reads and subtracts the fastest pair from every run.
//
// The Makefile gives three defines: HILSHARE_BOARD_<BOARD>, HILSHARE_STACK_SIZE and
// HILSHARE_APP_VERSION.

#ifndef HILSHARE_RUN_H
#define HILSHARE_RUN_H

#include <libtock/tock.h>
#include <stdint.h>
#include <stdio.h>

#include <type_traits>

#ifndef HILSHARE_APP_VERSION
#error "no HILSHARE_APP_VERSION: build with ./build-tab.sh"
#endif
#define HILSHARE_STRINGIFY_VALUE(value) #value
#define HILSHARE_STRINGIFY(value) HILSHARE_STRINGIFY_VALUE(value)

namespace {

// capsules_extra::cycle_count::DRIVER_NUM, and its commands.
constexpr uint32_t cycle_count_driver = 0x90008;
constexpr uint32_t cycle_count_start = 1;
constexpr uint32_t cycle_count_read = 2;
constexpr uint32_t cycle_count_reset = 3;
// The clock driver of the HILShare kernel. Command 1 returns the CPU clock in hertz.
constexpr uint32_t clock_rate_driver = 0xA0000;
constexpr uint32_t clock_rate_hertz = 1;
// The read pairs at the start of each check. The fastest pair is the overhead of the check.
constexpr uint32_t calibration_pairs = 32;

// crt0 puts the stack top at tock_app_memory_begins_at() + stack_size.
constexpr uintptr_t stack_size = HILSHARE_STACK_SIZE;
// Written over the free stack before a task. The deepest word that differs after the task
// is its peak.
constexpr uint32_t stack_pattern = 0xA5A5A5A5;
// Kept free below the frame of paint_stack, so the fill does not write a live frame.
constexpr uintptr_t stack_paint_margin = 256;
// The longest answer of a check line, with its terminator. A longer answer is cut to 64 bytes.
constexpr size_t answer_size = 65;
// The budget of a check with no limit on its time.
constexpr uint32_t no_budget = UINT32_MAX;
// The stack_bytes of a check whose stack was not painted. The key is then left off the line.
constexpr uintptr_t no_stack_bytes = 0;

// A time limit in microseconds for each board. A board that you leave out has no limit.
struct Budget {
  uint32_t nucleo_f411re = no_budget;
  uint32_t raspberry_pi_pico_2 = no_budget;
  uint32_t xiao_esp32c3 = no_budget;
  uint32_t nrf52840_dk = no_budget;
  uint32_t nucleo_h753zi = no_budget;
};

// How a check runs: warm-up runs off the clock, then timed samples. `us` is the mean of the
// samples, and the budget checks that mean. samples = 0 counts as 1, and warm_up = 0 gives the
// cold time.
struct Options {
  uint32_t warm_up = 1;
  uint32_t samples = 5;
  Budget budget = {};
};

// A uint32_t that prints as eight hex digits.
struct Hexadecimal {
  uint32_t value;
  bool operator==(const Hexadecimal&) const = default;
};

// The limit of the board of this build. build-tab.sh builds one time for each board, and the
// Makefile gives its define.
constexpr uint32_t budget_microseconds(Budget budget) {
#if defined(HILSHARE_BOARD_NUCLEO_F411RE)
  return budget.nucleo_f411re;
#elif defined(HILSHARE_BOARD_RASPBERRY_PI_PICO_2)
  return budget.raspberry_pi_pico_2;
#elif defined(HILSHARE_BOARD_XIAO_ESP32C3)
  return budget.xiao_esp32c3;
#elif defined(HILSHARE_BOARD_NRF52840_DK)
  return budget.nrf52840_dk;
#elif defined(HILSHARE_BOARD_NUCLEO_H753ZI)
  return budget.nucleo_h753zi;
#else
#error "no board define: build with ./build-tab.sh"
#endif
}

// The cycle counter and the CPU clock.
struct Timer {
  uint32_t clock_hz;
};

// One run of your app: the timer and the tally of the checks.
struct Run {
  Timer timer;
  int passed;
  int total;
};

// Keeps `value`, and each memory write before this point, inside the timed section. A number, an
// enum or a pointer stays in a register; any other value goes through its address.
template <typename Value>
inline void keep(Value& value) {
  if constexpr ((std::is_arithmetic_v<Value> || std::is_enum_v<Value> || std::is_pointer_v<Value>)
                && sizeof(Value) <= sizeof(void*)) {
    if constexpr (std::is_const_v<Value>) {
      asm volatile("" : : "r"(value) : "memory");
    } else {
      asm volatile("" : "+r"(value) : : "memory");
    }
  } else {
    asm volatile("" : : "r"(&value) : "memory");
  }
}

// CYCCNT is 32 bits. Unsigned subtraction holds across one wrap.
uint32_t read_cycles() {
  uint64_t count = 0;
  tock_command_return_u64_to_returncode(command(cycle_count_driver, cycle_count_read, 0, 0), &count);
  return static_cast<uint32_t>(count);
}

// Starts the cycle counter. Returns the check name of the driver that is not available, or
// nullptr.
const char* start_timer(Timer& timer) {
  if (tock_command_return_u32_to_returncode(command(clock_rate_driver, clock_rate_hertz, 0, 0),
                                            &timer.clock_hz) != RETURNCODE_SUCCESS) {
    return "clock_rate";
  }
  [[maybe_unused]] syscall_return_t reset = command(cycle_count_driver, cycle_count_reset, 0, 0);
  if (tock_command_return_novalue_to_returncode(command(cycle_count_driver, cycle_count_start, 0, 0))
      != RETURNCODE_SUCCESS) {
    return "cycle_counter";
  }
  return nullptr;
}

// The round trip of one counter read: the minimum of calibration_pairs back-to-back pairs. A
// read is a system call, and the minimum is the pair with the kernel path in the caches.
uint32_t measure_overhead_cycles() {
  uint32_t minimum = UINT32_MAX;
  for (uint32_t pair = 0; pair < calibration_pairs; pair++) {
    uint32_t before = read_cycles();
    uint32_t after = read_cycles();
    uint32_t elapsed = after - before;
    minimum = elapsed < minimum ? elapsed : minimum;
  }
  return minimum;
}

// Fills stack_pattern from the stack limit to stack_paint_margin below this frame, and returns
// the end of the fill. Returns 0 if that span is empty.
__attribute__((noinline)) uintptr_t paint_stack() {
  volatile uint8_t frame_marker = 0;
  uintptr_t frame = reinterpret_cast<uintptr_t>(&frame_marker);
  uintptr_t start = reinterpret_cast<uintptr_t>(tock_app_memory_begins_at());
  uintptr_t end = frame > stack_paint_margin ? (frame - stack_paint_margin) & ~uintptr_t{3} : 0;
  if (end <= start) {
    return 0;
  }
  for (uintptr_t address = start; address < end; address += 4) {
    *reinterpret_cast<volatile uint32_t*>(address) = stack_pattern;
  }
  return end;
}

// From the stack top to the deepest word that does not hold stack_pattern. A task that
// stayed above the fill gives the depth of the fill end.
uintptr_t peak_stack_bytes(uintptr_t painted_end) {
  uintptr_t start = reinterpret_cast<uintptr_t>(tock_app_memory_begins_at());
  uintptr_t address = start;
  while (address < painted_end && *reinterpret_cast<volatile uint32_t*>(address) == stack_pattern) {
    address += 4;
  }
  return start + stack_size - address;
}

// Runs `task` once between two counter reads, and returns its cycles net of overhead_cycles.
// The task passes its inputs and its result through keep(), so its work stays between the two
// reads.
template <typename Task>
uint32_t measure_cycles(uint32_t overhead_cycles, Task task) {
  uint32_t before = read_cycles();
  task();
  uint32_t after = read_cycles();
  uint32_t elapsed = after - before;
  return elapsed > overhead_cycles ? elapsed - overhead_cycles : 0;
}

// cycles × 100 000 000 / clock_hz.
uint64_t hundredths_of_a_microsecond(const Timer& timer, uint32_t cycles) {
  return static_cast<uint64_t>(cycles) * 100000000u / timer.clock_hz;
}

// The decimal digits of `value`. newlib-nano printf has no 64-bit conversion.
void format_unsigned(char (&printed)[answer_size], uint64_t value) {
  char digits[20];
  size_t count = 0;
  do {
    digits[count++] = static_cast<char>('0' + value % 10);
    value /= 10;
  } while (value != 0);
  for (size_t index = 0; index < count; index++) {
    printed[index] = digits[count - 1 - index];
  }
  printed[count] = '\0';
}

// The text of an answer: a bool, a Hexadecimal, a floating-point number, or an integer in
// full decimal. For your own type, write a `void format_answer(char (&printed)[answer_size],
// YourType answer)` next to the type, after the include of this header.
template <typename Answer>
void format_answer(char (&printed)[answer_size], Answer answer) {
  if constexpr (std::is_same_v<Answer, bool>) {
    snprintf(printed, sizeof(printed), "%s", answer ? "true" : "false");
  } else if constexpr (std::is_same_v<Answer, Hexadecimal>) {
    snprintf(printed, sizeof(printed), "%08lx", static_cast<unsigned long>(answer.value));
  } else if constexpr (std::is_floating_point_v<Answer>) {
    snprintf(printed, sizeof(printed), "%.8g", static_cast<double>(answer));
  } else if constexpr (std::is_signed_v<Answer>) {
    int64_t value = answer;
    // Two's complement: the magnitude of INT64_MIN fits in a uint64_t.
    uint64_t magnitude = value < 0 ? ~static_cast<uint64_t>(value) + 1 : static_cast<uint64_t>(value);
    char digits[answer_size];
    format_unsigned(digits, magnitude);
    // A uint64_t has at most 20 decimal digits.
    snprintf(printed, sizeof(printed), "%s%.20s", value < 0 ? "-" : "", digits);
  } else {
    static_assert(std::is_integral_v<Answer>, "write a format_answer for this answer type");
    format_unsigned(printed, static_cast<uint64_t>(answer));
  }
}

// A white-space character or `=`, which would split a field of a check line.
bool separates_fields(char character) {
  return character == ' ' || character == '\t' || character == '\n' || character == '\r' || character == '\v'
      || character == '\f' || character == '=';
}

// Each separator in `text` as `_`, and an empty `text` as `_`, so a check line keeps one field
// for each key.
void make_spaceless(char (&text)[answer_size]) {
  if (text[0] == '\0') {
    text[0] = '_';
    text[1] = '\0';
  }
  for (char* character = text; *character != '\0'; character++) {
    if (separates_fields(*character)) {
      *character = '_';
    }
  }
}

// Prints `text` with each separator as `_`, and an empty `text` as `_`.
void print_spaceless(const char* text) {
  if (*text == '\0') {
    putchar('_');
  }
  for (; *text != '\0'; text++) {
    putchar(separates_fields(*text) ? '_' : *text);
  }
}

// Prints the check line. expected= is on the line only if an answer was wrong, and stack_bytes=
// only if the stack was painted.
template <typename Answer>
void report(Run& run, const char* name, bool answer_is_correct, Answer answer, Answer expected,
            uint32_t mean_cycles, uint32_t minimum_cycles, uint32_t maximum_cycles, uint32_t overhead_cycles,
            uint32_t samples, uintptr_t stack_bytes, uint32_t budget_microseconds) {
  char printed[answer_size];
  format_answer(printed, answer);
  make_spaceless(printed);
  uint64_t time = hundredths_of_a_microsecond(run.timer, mean_cycles);
  uint64_t overhead = hundredths_of_a_microsecond(run.timer, overhead_cycles);
  bool passed = answer_is_correct
      && (budget_microseconds == no_budget || time <= static_cast<uint64_t>(budget_microseconds) * 100);
  printf("HILSHARE_CHECK name=");
  print_spaceless(name);
  printf(" status=%s answer=%s", passed ? "PASS" : "FAIL", printed);
  if (!answer_is_correct) {
    format_answer(printed, expected);
    make_spaceless(printed);
    printf(" expected=%s", printed);
  }
  printf(" cycles=%lu min_cycles=%lu max_cycles=%lu us=%lu.%02lu overhead_us=%lu.%02lu samples=%lu",
         static_cast<unsigned long>(mean_cycles), static_cast<unsigned long>(minimum_cycles),
         static_cast<unsigned long>(maximum_cycles), static_cast<unsigned long>(time / 100),
         static_cast<unsigned long>(time % 100), static_cast<unsigned long>(overhead / 100),
         static_cast<unsigned long>(overhead % 100), static_cast<unsigned long>(samples));
  if (budget_microseconds != no_budget) {
    printf(" budget_us=%lu", static_cast<unsigned long>(budget_microseconds));
  }
  if (stack_bytes != no_stack_bytes) {
    printf(" stack_bytes=%lu", static_cast<unsigned long>(stack_bytes));
  }
  printf("\n");
  run.total++;
  run.passed += passed ? 1 : 0;
}

// warm_up + samples runs, each with a fresh input from setup(). The overhead comes from
// measure_overhead_cycles() before the first run, the stack peak from the first run, and the
// mean, the minimum and the maximum from the runs after the warm-up. The reported answer is the
// first wrong one, or the last one.
template <typename Answer, typename Setup, typename Task, typename IsCorrect>
void run_check(Run& run, const char* name, Answer expected, Setup setup, Task task, IsCorrect is_correct,
               Options options) {
  // The name comes first, so that the log names the check after a hang or an assert.
  printf("running ");
  print_spaceless(name);
  printf("\n");
  uint32_t overhead_cycles = measure_overhead_cycles();
  uint32_t samples = options.samples == 0 ? 1 : options.samples;
  uint32_t runs = options.warm_up + samples;
  uint64_t total_cycles = 0;
  uint32_t minimum_cycles = UINT32_MAX;
  uint32_t maximum_cycles = 0;
  uintptr_t stack_bytes = no_stack_bytes;
  bool all_correct = true;
  Answer reported{};
  for (uint32_t index = 0; index < runs; index++) {
    auto input = setup();
    uintptr_t painted_end = index == 0 ? paint_stack() : 0;
    Answer answer{};
    uint32_t cycles = measure_cycles(overhead_cycles, [&] {
      answer = task(input);
      keep(answer);
    });
    if (painted_end != 0) {
      stack_bytes = peak_stack_bytes(painted_end);
    }
    if (index >= options.warm_up) {
      total_cycles += cycles;
      minimum_cycles = cycles < minimum_cycles ? cycles : minimum_cycles;
      maximum_cycles = cycles > maximum_cycles ? cycles : maximum_cycles;
    }
    if (all_correct) {
      all_correct = is_correct(answer);
      reported = answer;
    }
  }
  report(run, name, all_correct, reported, expected, static_cast<uint32_t>(total_cycles / samples),
         minimum_cycles, maximum_cycles, overhead_cycles, samples, stack_bytes,
         budget_microseconds(options.budget));
}

// The input of a check with no setup.
struct NoInput {};

// Passes if every run of task returns expected, after setup() gives each run a fresh input.
// task takes that input by reference: `[](Buffer& buffer) { ... }`.
template <typename Answer, typename Setup, typename Task>
void check_with_setup(Run& run, const char* name, Answer expected, Setup setup, Task task, Options options = {}) {
  run_check(run, name, expected, setup, task, [&](const Answer& answer) { return answer == expected; },
            options);
}

// Passes if every run of task returns expected. A space or `=` in name or in the answer prints
// as `_`.
template <typename Answer, typename Task>
void check(Run& run, const char* name, Answer expected, Task task, Options options = {}) {
  check_with_setup(run, name, expected, [] { return NoInput{}; }, [&](NoInput&) { return task(); }, options);
}

// Passes if every run of task is within tolerance of expected, after setup() gives each run a
// fresh input. A NaN fails.
template <typename Number, typename Setup, typename Task>
void check_close_with_setup(Run& run, const char* name, Number expected, std::type_identity_t<Number> tolerance,
                            Setup setup, Task task, Options options = {}) {
  static_assert(std::is_floating_point_v<Number>, "check_close takes a float or a double");
  run_check(run, name, expected, setup, task,
            [&](Number answer) {
              Number difference = answer - expected;
              return difference <= tolerance && -difference <= tolerance;
            },
            options);
}

// Passes if every run of task is within tolerance of expected. A NaN fails.
template <typename Number, typename Task>
void check_close(Run& run, const char* name, Number expected, std::type_identity_t<Number> tolerance, Task task,
                 Options options = {}) {
  check_close_with_setup(run, name, expected, tolerance, [] { return NoInput{}; },
                         [&](NoInput&) { return task(); }, options);
}

// Prints the start lines and starts the timer. Returns false after it printed the failed
// check and the result.
bool start_run(Run& run) {
  // _isatty is 1 for fd 0 only, so newlib buffers stdout fully. A line buffer gives one console
  // write for each line. With no buffer, each part of a printf is a console write.
  static char line[256];
  setvbuf(stdout, line, _IOLBF, sizeof(line));
  printf("HILSHARE_START_EXECUTION\n");
  printf("HILSHARE_FIRMWARE=%s\n", HILSHARE_STRINGIFY(HILSHARE_APP_VERSION));
  if (const char* missing = start_timer(run.timer)) {
    printf("HILSHARE_CHECK name=%s status=FAIL\n", missing);
    printf("HILSHARE_RESULT=FAIL\n");
    return false;
  }
  return true;
}

// Prints the tally and the result. Call it after the last check.
void finish_run(const Run& run) {
  printf("HILSHARE_CHECKS_PASSED=%d/%d\n", run.passed, run.total);
  printf("HILSHARE_RESULT=%s\n", run.passed == run.total ? "PASS" : "FAIL");
}

}  // namespace

#endif  // HILSHARE_RUN_H
