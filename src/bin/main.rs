#![no_std]
#![no_main]
#![deny(
    clippy::mem_forget,
    reason = "mem::forget is generally not safe to do with esp_hal types, especially those \
    holding buffers for the duration of a data transfer."
)]
#![deny(clippy::large_stack_frames)]

use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_hal::main;
use esp_hal::time::Rate;
use gc9a01::mode::DisplayConfiguration;

use core::fmt::Write;

use pvr_project::{BRIGHTNESS, bounce, button_print, rotary_encoder, serial_loop, setup_display};
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::rmt::Rmt;
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Config, Spi};
use esp_hal::usb_serial_jtag::UsbSerialJtag;
use esp_hal_smartled::{SmartLedsAdapter, smart_led_buffer};
use smart_leds::colors::BLUE_VIOLET;
use smart_leds::{SmartLedsWrite as _, brightness};

use esp_alloc as _;

extern crate alloc;

// This creates a default app-descriptor required by the esp-idf bootloader.
// For more information see: <https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/system/app_image_format.html#application-description>
esp_bootloader_esp_idf::esp_app_desc!();

#[allow(
    clippy::large_stack_frames,
    reason = "it's not unusual to allocate larger buffers etc. in main"
)]
#[main]
fn main() -> ! {
    // esp_alloc::heap_allocator!(size: 300 * 1024);
    // generator version: 1.1.0

    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);

    // RMT and LED init
    let rmt = Rmt::new(peripherals.RMT, Rate::from_mhz(80)).unwrap();
    let mut data = smart_led_buffer!(1);
    let mut led = SmartLedsAdapter::new(rmt.channel0, peripherals.GPIO8, &mut data);
    led.write(brightness([BLUE_VIOLET].into_iter(), BRIGHTNESS))
        .unwrap();

    // display init
    let mut lcd_brightness = Output::new(peripherals.GPIO5, Level::Low, OutputConfig::default());
    let mut display = setup_display(
        peripherals.GPIO7,
        peripherals.GPIO2,
        Spi::new(
            peripherals.SPI2,
            Config::default()
                .with_frequency(Rate::from_mhz(40))
                .with_mode(Mode::_0),
        )
        .unwrap()
        .with_mosi(peripherals.GPIO0)
        .with_sck(peripherals.GPIO1),
    );
    let mut delay = Delay::default();
    display.init(&mut delay).unwrap();
    lcd_brightness.set_high();
    display.clear();
    display.flush().unwrap();

    let mut usb_serial = UsbSerialJtag::new(peripherals.USB_DEVICE);
    writeln!(
        usb_serial,
        "Enter a number to start a demo:\n\
         1. Cube bounce\n\
         2. UART LED setter\n\
         3. Print text when pressing the rotary knob\n\
         4. Rotary encoder test"
    )
    .unwrap();
    let chr = loop {
        if let Ok(chr) = usb_serial.read_byte() {
            break chr;
        }
    };

    let num = char::from_u32(chr.into()).unwrap().to_digit(10).unwrap();
    match num {
        1 => {
            writeln!(usb_serial, "Starting Cube bounce demo...").unwrap();
            bounce(&mut display, &mut led, &mut delay)
        }
        2 => {
            writeln!(
                usb_serial,
                "Starting Serial loop demo...\n\
                 Use \"color {{hex_code}}\" to set LED color"
            )
            .unwrap();
            serial_loop(usb_serial, led)
        }
        3 => {
            writeln!(usb_serial, "Press the rotary knob to print some text...").unwrap();
            button_print(peripherals.GPIO9, peripherals.IO_MUX);
        }
        4 => {
            writeln!(usb_serial, "Starting Rotary encoder test...").unwrap();
            rotary_encoder(peripherals.TIMG0, peripherals.GPIO6, peripherals.GPIO10)
        }
        _ => {
            writeln!(
                usb_serial,
                "invalid choice entered, reset the device to retry"
            )
            .unwrap();
            loop {}
        }
    }
}
