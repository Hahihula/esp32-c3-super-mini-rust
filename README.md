# esp32-c3-super-mini board

![svg of the board](wokwi_board/board.svg)

inspired by this great repository -> https://github.com/sidharthmohannair/Tutorial-ESP32-C3-Super-Mini

<img src="https://github.com/sidharthmohannair/Tutorial-ESP32-C3-Super-Mini/blob/main/images/pinout%20ESP32_supermini.jpg?raw=true" alt="board pinout" height="250">

You can find most of the information about the board there. Here I just want to stash some basic RUST examples compatible with esp_hal v1.3.0

You can also copy the .cargo/config.toml and build.rs files from this repository if you just want to build some rust code for the board.

## Just try it

`cargo build --release`

`cargo espflash flash --release`

`cargo espflash monitor`

## Examples

- [blink](examples/blink.rs)
  `cargo espflash flash --release --example blink`

- [pwm_led](examples/pwm_led.rs) — hardware PWM LED fading on GPIO8.
  `cargo espflash flash --release --example pwm_led`

  Wiring: LED=GPIO8.

- [sk6812 led strip](examples/sk6812_rgbw_embassy.rs)
  `cargo espflash flash --release --example sk6812_rgbw_embassy`

- [neopixel (ws2812b) led strip](examples/neopixel_ws2812b_embassy)
  `cargo espflash flash --release --example neopixel_ws2812b_embassy`

- [button](examples/button.rs)
  `cargo espflash flash --release --example button`

- [interrupt](examples/interrupt.rs)
  `cargo espflash flash --release --example interrupt`

- [aht20](examples/aht20.rs)
  `cargo espflash flash --release --example aht20`

- [bmp280_aht20_board](examples/bmp280_aht20_board.rs)
  `cargo espflash flash --release --example bmp280_aht20_board`

- [gc9a01_display](examples/gc9a01_display.rs) — 1.28" 240x240 round GC9A01 LCD over SPI with `embedded-graphics` drawing primitives (circles, crosshairs, text, rectangles).
  `cargo espflash flash --release --example gc9a01_display`

  Wiring: SCK=GPIO6, MOSI=GPIO7, RST=GPIO10, DC=GPIO2, CS=GPIO3, BLK=GPIO4.

- [vl53l0x](examples/vl53l0x.rs) — VL53L0X time-of-flight distance sensor: single-shot and continuous ranging, data-ready and threshold interrupts.
  `cargo espflash flash --release --example vl53l0x`

  Wiring: VIN=3V3, GND=GND, SCL=GPIO4, SDA=GPIO3, GPIO1 (interrupt)=GPIO1, XSHUT=GPIO0. The onboard LED lights up while something is closer than 10 cm. If the distances are too short, press BOOT at the start to calibrate the crosstalk.

## Simulate

There is the [wokwi simulator](https://wokwi.com/) and in the wokwi_board folder is custom board for it, so you can test your code without touching the real board. You just need:

  * Create a new [project on wokwi](https://wokwi.com/projects/new/rust-nostd-esp32-c3)
  * Click inside the code editor, press "F1" and choose "Load custom board file..."

## More compehersive 'Getting Started' (if you do not even have rust installed)

### Step 1: Install Rust Using Rustup

Just visit rustup.rs(https://rustup.rs) and proceed with their instructions for your operating system.

### Step 2: Install the esp32-c3-super-mini target

```bash
rustup target add riscv32imc-unknown-none-elf
```

### Step 3: Install ESPFlash

Install ESPFlash using Cargo

```bash
cargo install cargo-espflash
```

Verify Installation

```bash
cargo espflash --version
```

### Step 4: Clone the esp32-c3-super-mini-rust repository

```bash
git clone https://github.com/hahihula/esp32-c3-super-mini-rust.git
```

### Step 5: Connect the Board

Connect the board to your computer using a USB-c cable.

### Step 6: Build and Flash the Blink Example

```bash
cd esp32-c3-super-mini-rust
cargo build --release --example blink
cargo espflash flash --release --example blink
```

### Step 7: Monitor the Serial Output

```bash
cargo espflash monitor
```
