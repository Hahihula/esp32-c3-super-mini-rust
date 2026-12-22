//! Tests a VL53L0X time-of-flight distance sensor, including its interrupt pin
//!
//! The following wiring is assumed (usual breakout: VIN GND SCL SDA GPIO1 XSHUT):
//! - VIN   => 3V3
//! - GND   => GND
//! - SCL   => GPIO4
//! - SDA   => GPIO3
//! - GPIO1 => GPIO1 (interrupt output of the sensor, open-drain, active low)
//! - XSHUT => GPIO0 (reset input of the sensor, active low)
//!
//! The breakout must have pull-ups on SDA and SCL (nearly all of them do).
//! Remove the protective film from the sensor, it reflects the light back.
//! With the default settings the sensor sees up to about 1.2 m.
//!
//! What it does:
//! 1. resets the sensor with XSHUT and checks that it answers on I2C
//! 2. optionally calibrates the crosstalk, see below
//! 3. takes single-shot measurements
//! 4. measures continuously, the sensor signals every new sample with an interrupt
//! 5. forever: the sensor interrupts only when something gets close or goes away.
//!    The onboard LED (GPIO8) is on while something is close.
//!
//! Crosstalk is light that gets back to the sensor without reaching the target. It
//! makes the distances too short. If your sensor shows a few centimeters when
//! nothing is in front of it, point it at open space (2 m or more) and press the
//! BOOT button when the example asks for it. The result is lost on reset, so put
//! the printed value to CROSSTALK_CPS_PER_SPAD to keep it.

#![no_std]
#![no_main]

use core::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering},
};
use critical_section::Mutex;
use embedded_hal_bus::i2c::RefCellDevice;
use esp_backtrace as _;
use esp_hal::{
    delay::Delay,
    gpio::{DriveMode, Event, Input, InputConfig, Io, Level, Output, OutputConfig, Pull},
    handler,
    i2c::master::{Config as I2cConfig, Error as I2cError, I2c},
    main,
    time::{Duration, Instant, Rate},
    Blocking,
};
use esp_println::{print, println};
use vl53l0x::{GpioFunctionality, GpioPolarity, VL53L0x};

esp_bootloader_esp_idf::esp_app_desc!();

const SENSOR_ADDR: u8 = 0x29;
const REG_MODEL_ID: u8 = 0xC0;
const MODEL_ID: u8 = 0xEE;
const REG_RESULT_RANGE_STATUS: u8 = 0x14;
const REG_CROSSTALK_RATE: u8 = 0x20;
/// Range status of a valid measurement
const STATUS_VALID: u8 = 11;

/// Time for one measurement. Longer is more precise, the minimum is 20 ms.
const TIMING_BUDGET_US: u32 = 50_000;
/// Time between measurements in the continuous mode.
const PERIOD_MS: u32 = 100;

/// Crosstalk of your sensor in counts per second and SPAD (light detector),
/// 0 turns the compensation off.
const CROSSTALK_CPS_PER_SPAD: u32 = 0;
/// More than this is not crosstalk, there must be a target in front of the sensor.
const MAX_CROSSTALK_CPS_PER_SPAD: u32 = 25_000;

/// Closer than this is "near". The gap between NEAR_MM and FAR_MM is a hysteresis,
/// so that a target right at the limit does not cause a flood of interrupts.
const NEAR_MM: u16 = 100;
/// Further than this is "far".
const FAR_MM: u16 = 150;

static INT_PIN: Mutex<RefCell<Option<Input>>> = Mutex::new(RefCell::new(None));
static INT_FIRED: AtomicBool = AtomicBool::new(false);

#[handler]
fn handler() {
    critical_section::with(|cs| {
        if let Some(pin) = INT_PIN.borrow_ref_mut(cs).as_mut() {
            if pin.is_interrupt_set() {
                pin.clear_interrupt();
                // I2C is slow, so only leave a note for the main loop here.
                INT_FIRED.store(true, Ordering::Release);
            }
        }
    });
}

/// Waits for the interrupt of the sensor. Returns false on timeout.
fn wait_for_interrupt(timeout: Duration) -> bool {
    let start = Instant::now();
    while !INT_FIRED.load(Ordering::Acquire) {
        if start.elapsed() > timeout {
            return false;
        }
    }
    INT_FIRED.store(false, Ordering::Release);
    true
}

/// The last measurement with its quality, which the driver does not provide.
struct Reading {
    mm: u16,
    status: u8,
    /// Strength of the reflected signal
    signal_kcps: u32,
    /// Strength of the ambient light
    ambient_kcps: u32,
    /// Number of active light detectors, multiplied by 256
    spads_x256: u32,
}

impl Reading {
    fn read(bus: &RefCell<I2c<'_, Blocking>>) -> Result<Self, I2cError> {
        let mut buf = [0u8; 12];
        bus.borrow_mut()
            .write_read(SENSOR_ADDR, &[REG_RESULT_RANGE_STATUS], &mut buf)?;
        let word = |i: usize| u16::from_be_bytes([buf[i], buf[i + 1]]);
        // The rates are fixed-point numbers in Mcps with 7 fractional bits
        Ok(Self {
            mm: word(10),
            status: (buf[0] >> 3) & 0x0F,
            signal_kcps: word(6) as u32 * 1000 / 128,
            ambient_kcps: word(8) as u32 * 1000 / 128,
            spads_x256: word(2) as u32,
        })
    }

    /// The sensor reports some distance even if the measurement failed.
    fn is_valid(&self) -> bool {
        self.status == STATUS_VALID
    }

    fn print(&self) {
        if self.is_valid() {
            print!("{} mm", self.mm);
        } else {
            let reason = match self.status {
                1..=3 => "hardware failure",
                4 => "signal too weak",
                6 | 9 => "phase failure, target out of range",
                8 | 10 => "below the minimum range",
                _ => "no measurement",
            };
            print!("invalid: {} (raw {} mm)", reason, self.mm);
        }
        println!(
            " [status {}, signal {} kcps, ambient {} kcps]",
            self.status, self.signal_kcps, self.ambient_kcps
        );
    }
}

/// Sets how much signal the sensor subtracts as crosstalk.
fn set_crosstalk(bus: &RefCell<I2c<'_, Blocking>>, cps_per_spad: u32) -> Result<(), I2cError> {
    // The register is a fixed-point number in Mcps with 13 fractional bits
    let [msb, lsb] = ((cps_per_spad * 8192 / 1_000_000) as u16).to_be_bytes();
    bus.borrow_mut()
        .write(SENSOR_ADDR, &[REG_CROSSTALK_RATE, msb, lsb])
}

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let delay = Delay::new();

    println!("VL53L0X example");

    // The onboard LED is active low
    let mut led = Output::new(peripherals.GPIO8, Level::High, OutputConfig::default());

    // Open-drain, because on many breakouts XSHUT is pulled up to 2.8 V only
    let mut xshut = Output::new(
        peripherals.GPIO0,
        Level::Low,
        OutputConfig::default()
            .with_drive_mode(DriveMode::OpenDrain)
            .with_pull(Pull::Up),
    );

    let mut io = Io::new(peripherals.IO_MUX);
    io.set_interrupt_handler(handler);
    let mut int_pin = Input::new(
        peripherals.GPIO1,
        InputConfig::default().with_pull(Pull::Up),
    );
    critical_section::with(|cs| {
        int_pin.listen(Event::FallingEdge);
        INT_PIN.borrow_ref_mut(cs).replace(int_pin);
    });

    let mut i2c = I2c::new(
        peripherals.I2C0,
        I2cConfig::default().with_frequency(Rate::from_khz(400)),
    )
    .unwrap()
    .with_sda(peripherals.GPIO3)
    .with_scl(peripherals.GPIO4);

    // --- 1. Reset and detection ---
    println!("--- 1. Reset and detection");
    let mut id = [0u8];
    delay.delay_millis(10);
    if i2c.write_read(SENSOR_ADDR, &[REG_MODEL_ID], &mut id).is_ok() {
        println!("Sensor answers while XSHUT is low, check the XSHUT wire");
    } else {
        println!("No answer while XSHUT is low, as expected");
    }

    xshut.set_high();
    delay.delay_millis(10); // the sensor needs 1.2 ms to boot

    loop {
        match i2c.write_read(SENSOR_ADDR, &[REG_MODEL_ID], &mut id) {
            Ok(()) if id[0] == MODEL_ID => break,
            Ok(()) => println!("Unexpected model ID 0x{:02X}, is it a VL53L0X?", id[0]),
            Err(e) => println!("Sensor not found ({:?}), check the wiring", e),
        }
        delay.delay_millis(2000);
    }
    println!("VL53L0X found");

    // Shared, because we also read the quality of the measurements on our own
    let bus = RefCell::new(i2c);
    let mut sensor = VL53L0x::new(RefCellDevice::new(&bus)).expect("sensor init failed");
    if !sensor
        .set_measurement_timing_budget(TIMING_BUDGET_US)
        .unwrap()
    {
        println!("Timing budget not accepted, using the default");
    }

    // --- 2. Crosstalk calibration ---
    println!("--- 2. Crosstalk calibration");
    set_crosstalk(&bus, CROSSTALK_CPS_PER_SPAD).unwrap();
    let boot_button = Input::new(
        peripherals.GPIO9,
        InputConfig::default().with_pull(Pull::Up),
    );
    println!("To calibrate, point the sensor at open space and press BOOT within 5 s");
    let start = Instant::now();
    while boot_button.is_high() && start.elapsed() < Duration::from_secs(5) {}
    if boot_button.is_low() {
        // Without a target, all the signal that is left is crosstalk
        set_crosstalk(&bus, 0).unwrap();
        delay.delay_millis(1000); // time to move the hand away
        let mut sum = 0;
        for _ in 0..20 {
            sensor.read_range_single_millimeters_blocking().unwrap();
            let reading = Reading::read(&bus).unwrap();
            sum += reading.signal_kcps * 1000 / (reading.spads_x256 / 256).max(1);
        }
        let crosstalk = sum / 20;
        if crosstalk <= MAX_CROSSTALK_CPS_PER_SPAD {
            set_crosstalk(&bus, crosstalk).unwrap();
            println!("Calibrated, CROSSTALK_CPS_PER_SPAD = {}", crosstalk);
        } else {
            set_crosstalk(&bus, CROSSTALK_CPS_PER_SPAD).unwrap();
            println!("Not calibrated, something is in view ({} cps per SPAD)", crosstalk);
        }
    } else {
        println!("Skipped, using {} cps per SPAD", CROSSTALK_CPS_PER_SPAD);
    }

    // --- 3. Single-shot measurements ---
    println!("--- 3. Single-shot measurements");
    for _ in 0..10 {
        match sensor.read_range_single_millimeters_blocking() {
            Ok(_) => Reading::read(&bus).unwrap().print(),
            Err(e) => println!("Measurement failed: {:?}", e),
        }
        delay.delay_millis(200);
    }

    // --- 4. Interrupt on every new sample ---
    println!("--- 4. Interrupt on every new sample");
    sensor
        .set_gpio_config(GpioFunctionality::NewSampleReady, GpioPolarity::ActiveLow)
        .unwrap();
    // Forget the edges caused by the single-shot measurements
    INT_FIRED.store(false, Ordering::Release);
    sensor.start_continuous(PERIOD_MS).unwrap();

    let mut interrupts = 0;
    let mut last = Instant::now();
    for _ in 0..30 {
        if !wait_for_interrupt(Duration::from_millis(1000)) {
            println!("No interrupt for 1 s, check the GPIO1 wire of the sensor");
            // Release the interrupt line, in case we missed an edge
            sensor.clear_interrupt_status().unwrap();
            continue;
        }
        interrupts += 1;
        print!("interrupt after {} ms: ", last.elapsed().as_millis());
        last = Instant::now();
        // The sample is ready, so this returns at once. It also clears the
        // interrupt in the sensor, which releases the line.
        match sensor.read_range_continuous_millimeters_blocking() {
            Ok(_) => Reading::read(&bus).unwrap().print(),
            Err(e) => println!("read failed: {:?}", e),
        }
    }
    println!("{} of 30 interrupts received", interrupts);

    // --- 5. Interrupt only when a target gets close or goes away ---
    println!("--- 5. Threshold interrupts, move your hand to the sensor and back");
    println!("near: < {} mm, far: > {} mm", NEAR_MM, FAR_MM);
    sensor.set_interrupt_thresholds_mm(NEAR_MM, FAR_MM).unwrap();

    let mut near = false;
    loop {
        // Change the interrupt source only while the sensor is stopped
        sensor.stop_continuous().unwrap();
        delay.delay_millis(2 * TIMING_BUDGET_US / 1000);
        let event = if near {
            GpioFunctionality::LevelHigh // further than the high threshold
        } else {
            GpioFunctionality::LevelLow // closer than the low threshold
        };
        sensor
            .set_gpio_config(event, GpioPolarity::ActiveLow)
            .unwrap();
        INT_FIRED.store(false, Ordering::Release);
        sensor.start_continuous(PERIOD_MS).unwrap();

        // Nothing to do until the sensor calls. A real application could sleep here.
        let mut last_print = Instant::now();
        loop {
            let interrupt = wait_for_interrupt(Duration::from_millis(1000));
            let reading = Reading::read(&bus).unwrap();
            if interrupt {
                sensor.clear_interrupt_status().unwrap();
            }

            let changed = if near {
                // A lost target may not cause an interrupt, so check for it as well
                interrupt || !reading.is_valid()
            } else {
                // A failed measurement can look like a very close target
                interrupt && reading.is_valid()
            };
            if changed {
                near = !near;
                led.set_level(if near { Level::Low } else { Level::High });
                print!("{} ", if near { "NEAR" } else { "FAR " });
                print!("({}): ", if interrupt { "interrupt" } else { "target lost" });
                reading.print();
                break;
            }

            if last_print.elapsed() > Duration::from_secs(5) {
                last_print = Instant::now();
                print!("still {}: ", if near { "near" } else { "far" });
                reading.print();
            }
        }
    }
}
