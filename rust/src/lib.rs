//! The check code inside every [HILShare](https://hilshare.dev) app. You write the checks; this
//! crate runs each one a few times, times it with the cycle counter of the board, and prints the
//! lines that HILShare reads.
//!
//! ```ignore
//! hilshare_run::stack_size! {0x4000}
//!
//! fn main() {
//!     let Some(mut run) = hilshare_run::start!(Console::writer()) else {
//!         return;
//!     };
//!     run.check("crc32")
//!         .expect(Hexadecimal(0x414F_A339), || Hexadecimal(crc32(black_box(TEXT))));
//!     run.finish();
//! }
//! ```
//!
//! By default a check runs its task once to warm up the caches, then 5 more times on the clock.
//! `us` is the mean of those 5, `min_cycles` and `max_cycles` are the fastest and the slowest,
//! and every run has to give the expected answer. Each check first times 32 back-to-back counter
//! reads and subtracts the fastest pair from every run.

#![no_std]

use core::fmt::{Display, Formatter, Write};

use libtock::platform::Syscalls;
use libtock::runtime::TockSyscalls;

/// Sets up the stack of your app and tells this crate where it is. Put it once in `main.rs`, in
/// place of libtock's `stack_size!`, and keep the size equal to `--stack` in `build-tab.sh`.
#[macro_export]
macro_rules! stack_size {
    {$size:expr} => {
        ::libtock::runtime::stack_size! {$size}

        #[no_mangle]
        extern "Rust" fn hilshare_run_stack() -> (usize, usize) {
            (::core::ptr::addr_of!(STACK_MEMORY) as usize, $size)
        }
    };
}

/// Starts the run: prints the start lines and starts the timer. You get `None` if the board
/// can't be timed, and by then the failed check and the result are already printed.
#[macro_export]
macro_rules! start {
    ($console:expr) => {
        $crate::Run::start($console, env!("HILSHARE_BOARD"), env!("CARGO_PKG_VERSION"))
    };
}

extern "Rust" {
    /// The start and the size of `STACK_MEMORY`, from `stack_size!`.
    fn hilshare_run_stack() -> (usize, usize);
}

/// The boards that HILShare runs.
const BOARDS: [&str; 5] = [
    "nucleo-f411re",
    "raspberry-pi-pico-2",
    "xiao-esp32c3",
    "nrf52840-dk",
    "nucleo-h753zi",
];

/// A time limit in microseconds for each board. `..Budget::UNLIMITED` gives no limit to the
/// boards that you leave out.
#[derive(Clone, Copy)]
pub struct Budget {
    pub nucleo_f411re: u32,
    pub raspberry_pi_pico_2: u32,
    pub xiao_esp32c3: u32,
    pub nrf52840_dk: u32,
    pub nucleo_h753zi: u32,
}

impl Budget {
    /// No limit on any board.
    pub const UNLIMITED: Self = Self {
        nucleo_f411re: u32::MAX,
        raspberry_pi_pico_2: u32::MAX,
        xiao_esp32c3: u32::MAX,
        nrf52840_dk: u32::MAX,
        nucleo_h753zi: u32::MAX,
    };

    /// The limit of `board`. `u32::MAX` is no limit.
    fn microseconds(self, board: &str) -> u32 {
        match board {
            "nucleo-f411re" => self.nucleo_f411re,
            "raspberry-pi-pico-2" => self.raspberry_pi_pico_2,
            "xiao-esp32c3" => self.xiao_esp32c3,
            "nrf52840-dk" => self.nrf52840_dk,
            "nucleo-h753zi" => self.nucleo_h753zi,
            _ => u32::MAX,
        }
    }
}

/// A `u32` that prints as eight hex digits.
#[derive(PartialEq)]
pub struct Hexadecimal(pub u32);

impl Display for Hexadecimal {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> core::fmt::Result {
        write!(formatter, "{:08x}", self.0)
    }
}

/// Bytes that print as hex, two digits each. Handy for a digest or a cipher block.
#[derive(PartialEq)]
pub struct HexadecimalBytes<const LENGTH: usize>(pub [u8; LENGTH]);

impl<const LENGTH: usize> Display for HexadecimalBytes<LENGTH> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> core::fmt::Result {
        self.0
            .iter()
            .try_for_each(|byte| write!(formatter, "{byte:02x}"))
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for f32 {}
    impl Sealed for f64 {}
}

/// `f32` or `f64`, for `expect_close`.
pub trait Float: sealed::Sealed + Copy + Display {
    #[doc(hidden)]
    fn is_close(self, expected: Self, tolerance: Self) -> bool;
}

impl Float for f32 {
    fn is_close(self, expected: Self, tolerance: Self) -> bool {
        let difference = self - expected;
        difference <= tolerance && -difference <= tolerance
    }
}

impl Float for f64 {
    fn is_close(self, expected: Self, tolerance: Self) -> bool {
        let difference = self - expected;
        difference <= tolerance && -difference <= tolerance
    }
}

/// `capsules_extra::cycle_count::DRIVER_NUM`, and its commands.
const CYCLE_COUNT_DRIVER: u32 = 0x90008;
const CYCLE_COUNT_START: u32 = 1;
const CYCLE_COUNT_READ: u32 = 2;
const CYCLE_COUNT_RESET: u32 = 3;
/// The clock driver of the HILShare kernel. Command 1 returns the CPU clock in hertz.
const CLOCK_RATE_DRIVER: u32 = 0xA0000;
const CLOCK_RATE_HERTZ: u32 = 1;
/// The read pairs at the start of each check. The fastest pair is the overhead of the check.
const CALIBRATION_PAIRS: u32 = 32;

/// Written over the free stack before a task. The deepest word that differs after the task
/// is its peak.
const STACK_PATTERN: u32 = 0xA5A5_A5A5;
/// Kept free below the frame of `paint_stack`, so the fill does not write a live frame.
const STACK_PAINT_MARGIN: usize = 256;

/// The `Display` form of a value with each white-space character and each `=` as `_`, and an
/// empty form as `_`, so a check line keeps one field for each key.
struct Spaceless<'a, Value: Display + ?Sized>(&'a Value);

impl<Value: Display + ?Sized> Display for Spaceless<'_, Value> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> core::fmt::Result {
        struct Underscores<'a, 'b> {
            formatter: &'a mut Formatter<'b>,
            wrote: bool,
        }
        impl Write for Underscores<'_, '_> {
            fn write_str(&mut self, text: &str) -> core::fmt::Result {
                for character in text.chars() {
                    let separator = character.is_whitespace() || character == '=';
                    self.formatter
                        .write_char(if separator { '_' } else { character })?;
                    self.wrote = true;
                }
                Ok(())
            }
        }
        let mut underscores = Underscores {
            formatter,
            wrote: false,
        };
        write!(underscores, "{}", self.0)?;
        if !underscores.wrote {
            underscores.formatter.write_char('_')?;
        }
        Ok(())
    }
}

/// The block of `Buffered`.
const BLOCK_SIZE: usize = 256;

/// A writer that collects text and sends it to `output` in blocks of `BLOCK_SIZE` bytes, so a
/// check line takes a few console writes, not one for each field.
struct Buffered<'a, Output: Write + 'a> {
    output: &'a mut Output,
    bytes: [u8; BLOCK_SIZE],
    length: usize,
}

impl<'a, Output: Write + 'a> Buffered<'a, Output> {
    fn new(output: &'a mut Output) -> Self {
        Self {
            output,
            bytes: [0; BLOCK_SIZE],
            length: 0,
        }
    }

    fn flush(&mut self) -> core::fmt::Result {
        // Each block holds whole characters, so it is valid UTF-8.
        let text =
            core::str::from_utf8(&self.bytes[..self.length]).map_err(|_| core::fmt::Error)?;
        self.output.write_str(text)?;
        self.length = 0;
        Ok(())
    }
}

impl<Output: Write> Write for Buffered<'_, Output> {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        for character in text.chars() {
            let mut encoded = [0; 4];
            let encoded = character.encode_utf8(&mut encoded).as_bytes();
            if self.length + encoded.len() > BLOCK_SIZE {
                self.flush()?;
            }
            self.bytes[self.length..self.length + encoded.len()].copy_from_slice(encoded);
            self.length += encoded.len();
        }
        Ok(())
    }
}

/// The cycle counter and the CPU clock.
struct Timer {
    clock_hz: u32,
}

impl Timer {
    /// Starts the cycle counter. `Err` holds the check name of the driver that is not
    /// available.
    fn start() -> Result<Self, &'static str> {
        let clock_hz = TockSyscalls::command(CLOCK_RATE_DRIVER, CLOCK_RATE_HERTZ, 0, 0)
            .get_success_u32()
            .ok_or("clock_rate")?;
        let _ = TockSyscalls::command(CYCLE_COUNT_DRIVER, CYCLE_COUNT_RESET, 0, 0);
        if !TockSyscalls::command(CYCLE_COUNT_DRIVER, CYCLE_COUNT_START, 0, 0).is_success() {
            return Err("cycle_counter");
        }
        Ok(Self { clock_hz })
    }

    /// `cycles × 100 000 000 / clock_hz`.
    fn hundredths_of_a_microsecond(&self, cycles: u32) -> u64 {
        u64::from(cycles) * 100_000_000 / u64::from(self.clock_hz)
    }
}

/// The round trip of one counter read: the minimum of `CALIBRATION_PAIRS` back-to-back pairs.
/// A read is a system call, and the minimum is the pair with the kernel path in the caches.
fn measure_overhead_cycles() -> u32 {
    (0..CALIBRATION_PAIRS)
        .map(|_| {
            let before = read_cycles();
            let after = read_cycles();
            after.wrapping_sub(before)
        })
        .min()
        .unwrap_or(0)
}

/// Runs `task` once between two counter reads. Returns its result and its cycles, net of
/// `overhead_cycles`.
fn measure_cycles<T>(overhead_cycles: u32, task: impl FnOnce() -> T) -> (T, u32) {
    let before = read_cycles();
    let result = core::hint::black_box(task());
    let after = read_cycles();
    let cycles = after.wrapping_sub(before).saturating_sub(overhead_cycles);
    (result, cycles)
}

/// The timed samples of one check, net of the overhead.
struct Timing {
    mean_cycles: u32,
    minimum_cycles: u32,
    maximum_cycles: u32,
    overhead_cycles: u32,
    sample_count: u32,
}

/// `CYCCNT` is 32 bits. `wrapping_sub` holds across one wrap.
fn read_cycles() -> u32 {
    TockSyscalls::command(CYCLE_COUNT_DRIVER, CYCLE_COUNT_READ, 0, 0)
        .get_success_u64()
        .map_or(0, |count| count as u32)
}

/// The start and the size of the stack.
fn stack() -> (usize, usize) {
    // SAFETY: `stack_size!` defines the function, and it only reads an address.
    unsafe { hilshare_run_stack() }
}

/// Fills `STACK_PATTERN` from the stack limit to `STACK_PAINT_MARGIN` below this frame, and
/// returns the end of the fill. `None` if that span is empty.
#[inline(never)]
fn paint_stack() -> Option<usize> {
    let frame_marker = 0u8;
    let frame = core::hint::black_box(core::ptr::addr_of!(frame_marker)) as usize;
    let (start, _) = stack();
    let end = frame.saturating_sub(STACK_PAINT_MARGIN) & !3;
    if end <= start {
        return None;
    }
    let mut address = start;
    while address < end {
        // SAFETY: [start, end) is in the stack memory, below every live frame.
        unsafe { core::ptr::write_volatile(address as *mut u32, STACK_PATTERN) };
        address += 4;
    }
    Some(end)
}

/// From the stack top to the deepest word that does not hold `STACK_PATTERN`. A task that
/// stayed above the fill gives the depth of the fill end.
fn peak_stack_bytes(painted_end: usize) -> usize {
    let (start, size) = stack();
    let mut address = start;
    // SAFETY: [start, painted_end) is in the stack memory.
    while address < painted_end
        && unsafe { core::ptr::read_volatile(address as *const u32) } == STACK_PATTERN
    {
        address += 4;
    }
    start + size - address
}

/// One run of your app: the console, the timer, and the tally of the checks.
pub struct Run<Output: Write> {
    console: Output,
    board: &'static str,
    timer: Timer,
    passed: usize,
    total: usize,
}

impl<Output: Write> Run<Output> {
    /// Use `start!`, which fills in the board and the version of your app.
    #[doc(hidden)]
    #[must_use]
    pub fn start(mut console: Output, board: &'static str, firmware: &str) -> Option<Self> {
        let _ = writeln!(console, "HILSHARE_START_EXECUTION");
        let _ = writeln!(console, "HILSHARE_FIRMWARE={}", Spaceless(firmware));
        if !BOARDS.contains(&board) {
            let _ = writeln!(console, "HILSHARE_CHECK name=board status=FAIL");
            let _ = writeln!(console, "HILSHARE_RESULT=FAIL");
            return None;
        }
        match Timer::start() {
            Ok(timer) => Some(Self {
                console,
                board,
                timer,
                passed: 0,
                total: 0,
            }),
            Err(missing) => {
                let _ = writeln!(console, "HILSHARE_CHECK name={missing} status=FAIL");
                let _ = writeln!(console, "HILSHARE_RESULT=FAIL");
                None
            }
        }
    }

    /// The board of this build, for code that differs between the boards.
    #[must_use]
    pub fn board(&self) -> &'static str {
        self.board
    }

    /// Starts a check called `name`. It runs when you call `.expect` or `.expect_close`.
    pub fn check<'check>(&'check mut self, name: &'check str) -> Check<'check, Output> {
        Check {
            run: self,
            name,
            warm_up_runs: 1,
            sample_count: 5,
            budget: Budget::UNLIMITED,
        }
    }

    /// Prints the tally and the result. Call it after the last check.
    pub fn finish(mut self) {
        let _ = writeln!(
            self.console,
            "HILSHARE_CHECKS_PASSED={}/{}",
            self.passed, self.total
        );
        let _ = writeln!(
            self.console,
            "HILSHARE_RESULT={}",
            if self.passed == self.total {
                "PASS"
            } else {
                "FAIL"
            }
        );
    }

    /// Prints the check line. `expected=` is on the line only if an answer was wrong, and
    /// `stack_bytes=` only if the stack was painted.
    #[allow(clippy::too_many_arguments)]
    fn report(
        &mut self,
        name: &str,
        answer_is_correct: bool,
        answer: &impl Display,
        expected: &impl Display,
        timing: &Timing,
        stack_bytes: Option<usize>,
        budget_microseconds: Option<u32>,
    ) {
        let time = self.timer.hundredths_of_a_microsecond(timing.mean_cycles);
        let overhead = self
            .timer
            .hundredths_of_a_microsecond(timing.overhead_cycles);
        let passed = answer_is_correct
            && budget_microseconds.is_none_or(|budget| time <= u64::from(budget) * 100);
        let status = if passed { "PASS" } else { "FAIL" };
        let mut line = Buffered::new(&mut self.console);
        let _ = write!(
            line,
            "HILSHARE_CHECK name={} status={status} answer={}",
            Spaceless(name),
            Spaceless(answer)
        );
        if !answer_is_correct {
            let _ = write!(line, " expected={}", Spaceless(expected));
        }
        let _ = write!(
            line,
            " cycles={} min_cycles={} max_cycles={} us={}.{:02} overhead_us={}.{:02} samples={}",
            timing.mean_cycles,
            timing.minimum_cycles,
            timing.maximum_cycles,
            time / 100,
            time % 100,
            overhead / 100,
            overhead % 100,
            timing.sample_count
        );
        if let Some(budget) = budget_microseconds {
            let _ = write!(line, " budget_us={budget}");
        }
        if let Some(stack_bytes) = stack_bytes {
            let _ = write!(line, " stack_bytes={stack_bytes}");
        }
        let _ = writeln!(line);
        let _ = line.flush();
        self.total += 1;
        self.passed += usize::from(passed);
    }
}

/// A check that you're setting up. Nothing runs until `.expect` or `.expect_close`.
#[must_use = "a check runs only at .expect or .expect_close"]
pub struct Check<'check, Output: Write> {
    run: &'check mut Run<Output>,
    name: &'check str,
    warm_up_runs: u32,
    sample_count: u32,
    budget: Budget,
}

impl<'check, Output: Write> Check<'check, Output> {
    /// Runs the task this many times off the clock first, to warm up the caches. Default 1.
    /// `0` gives you the cold time.
    pub fn warm_up(mut self, runs: u32) -> Self {
        self.warm_up_runs = runs;
        self
    }

    /// Times this many runs. `us` is their mean. Default 5, and `0` counts as 1.
    pub fn samples(mut self, count: u32) -> Self {
        self.sample_count = count.max(1);
        self
    }

    /// Fails the check if the mean time is over the limit of this board.
    pub fn budget(mut self, budget: Budget) -> Self {
        self.budget = budget;
        self
    }

    /// Makes a fresh input before each run, off the clock. The task then gets `&mut` of it.
    /// Use it when the task changes its input, like an in-place FFT.
    pub fn setup<Input, Setup: FnMut() -> Input>(
        self,
        setup: Setup,
    ) -> SetupCheck<'check, Output, Setup> {
        SetupCheck { check: self, setup }
    }

    /// Passes if every run of `task` returns `expected`.
    pub fn expect<Answer: PartialEq + Display>(
        self,
        expected: Answer,
        mut task: impl FnMut() -> Answer,
    ) {
        self.setup(|| ()).expect(expected, |_: &mut ()| task());
    }

    /// Passes if every run of `task` is within `tolerance` of `expected`. A NaN fails.
    pub fn expect_close<Number: Float>(
        self,
        expected: Number,
        tolerance: Number,
        mut task: impl FnMut() -> Number,
    ) {
        self.setup(|| ())
            .expect_close(expected, tolerance, |_: &mut ()| task());
    }
}

/// A check with a setup step. Nothing runs until `.expect` or `.expect_close`.
#[must_use = "a check runs only at .expect or .expect_close"]
pub struct SetupCheck<'check, Output: Write, Setup> {
    check: Check<'check, Output>,
    setup: Setup,
}

impl<Output: Write, Setup> SetupCheck<'_, Output, Setup> {
    /// Passes if every run of `task` returns `expected`.
    pub fn expect<Input, Answer: PartialEq + Display>(
        self,
        expected: Answer,
        task: impl FnMut(&mut Input) -> Answer,
    ) where
        Setup: FnMut() -> Input,
    {
        self.run_and_report(&expected, |answer| *answer == expected, task);
    }

    /// Passes if every run of `task` is within `tolerance` of `expected`. A NaN fails.
    pub fn expect_close<Input, Number: Float>(
        self,
        expected: Number,
        tolerance: Number,
        task: impl FnMut(&mut Input) -> Number,
    ) where
        Setup: FnMut() -> Input,
    {
        self.run_and_report(
            &expected,
            |answer: &Number| answer.is_close(expected, tolerance),
            task,
        );
    }

    /// `warm_up_runs + sample_count` runs, each with a fresh input. The overhead comes from
    /// `measure_overhead_cycles` before the first run, the stack peak from the first run, and the
    /// mean, the minimum and the maximum from the runs after the warm-up. The reported answer is
    /// the first wrong one, or the last one.
    fn run_and_report<Input, Answer: Display>(
        self,
        expected: &impl Display,
        is_correct: impl Fn(&Answer) -> bool,
        mut task: impl FnMut(&mut Input) -> Answer,
    ) where
        Setup: FnMut() -> Input,
    {
        let SetupCheck { check, mut setup } = self;
        let Check {
            run,
            name,
            warm_up_runs,
            sample_count,
            budget,
        } = check;
        // The name comes first, so that the log names the check after a hang or a panic.
        let _ = writeln!(run.console, "running {}", Spaceless(name));
        let overhead_cycles = measure_overhead_cycles();
        let mut stack_bytes = None;
        let mut total_cycles: u64 = 0;
        let mut minimum_cycles = u32::MAX;
        let mut maximum_cycles = 0;
        let mut all_correct = true;
        let mut reported = None;
        for index in 0..warm_up_runs.saturating_add(sample_count) {
            let mut input = setup();
            let painted_end = if index == 0 { paint_stack() } else { None };
            let (answer, cycles) = measure_cycles(overhead_cycles, || task(&mut input));
            if let Some(painted_end) = painted_end {
                stack_bytes = Some(peak_stack_bytes(painted_end));
            }
            if index >= warm_up_runs {
                total_cycles += u64::from(cycles);
                minimum_cycles = minimum_cycles.min(cycles);
                maximum_cycles = maximum_cycles.max(cycles);
            }
            if all_correct {
                all_correct = is_correct(&answer);
                reported = Some(answer);
            }
        }
        let timing = Timing {
            mean_cycles: (total_cycles / u64::from(sample_count)) as u32,
            minimum_cycles,
            maximum_cycles,
            overhead_cycles,
            sample_count,
        };
        let limit = Some(budget.microseconds(run.board)).filter(|&limit| limit != u32::MAX);
        if let Some(answer) = reported {
            run.report(
                name,
                all_correct,
                &answer,
                expected,
                &timing,
                stack_bytes,
                limit,
            );
        }
    }
}
