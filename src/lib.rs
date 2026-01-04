#![no_std]

use arrayvec::ArrayString;
use core::cell::RefCell;
use core::fmt::Debug;
use core::str::FromStr;
use core::{convert::From, fmt::Write};
use critical_section::Mutex;
use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::text::{Alignment, Text};
use esp_hal::handler;
use esp_hal::peripherals::{IO_MUX, TIMG0};
use esp_hal::time::Duration;
use esp_hal::timer::PeriodicTimer;
use esp_hal::timer::timg::TimerGroup;
use nalgebra::ComplexField;
use profont::PROFONT_14_POINT;
use smart_leds::hsv::{Hsv, hsv2rgb};
use smart_leds::{RGB, RGB8};

use embedded_graphics::geometry::AnchorPoint;
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::{ContainsPoint, Drawable, Point, RgbColor, Size, WebColors};
use embedded_graphics::primitives::{Circle, PrimitiveStyleBuilder, Rectangle, StyledDrawable};
use embedded_hal::spi::SpiDevice;
use embedded_hal_bus::spi::{ExclusiveDevice, NoDelay};
use esp_hal::gpio::{
    Event, Input, InputConfig, InputPin, Io, Level, OutputConfig, OutputPin, Pull,
};
use esp_hal::{Blocking, gpio::Output, spi::master::Spi, usb_serial_jtag::UsbSerialJtag};
use gc9a01::mode::BufferedGraphics;
use gc9a01::{
    Gc9a01,
    prelude::{DisplayResolution240x240, DisplayRotation, SPIInterface},
};
use nalgebra::{Unit, Vector2};
use smart_leds::{SmartLedsWrite, brightness};

pub const BRIGHTNESS: u8 = 10;

pub fn serial_loop<O>(mut usb_serial: UsbSerialJtag<Blocking>, mut led: O) -> !
where
    O: SmartLedsWrite,
    <O as SmartLedsWrite>::Color: From<RGB<u8>>,
    <O as SmartLedsWrite>::Error: core::fmt::Debug,
{
    loop {
        let mut buf = [0u8; 30];
        'buffer: for chr in &mut buf {
            loop {
                if let Ok(byte) = usb_serial.read_byte() {
                    if byte == u8::try_from('\r').unwrap() {
                        break 'buffer;
                    }
                    *chr = byte;
                    usb_serial.write(&[byte]).unwrap();
                    break;
                }
            }
        }
        let text = str::from_utf8(&buf)
            .unwrap()
            .trim_end_matches(char::from(0));
        writeln!(usb_serial).unwrap();
        writeln!(usb_serial, "Read bytes: {text:?}").unwrap();
        if let Some(color_str) = text.strip_prefix("color ")
            && color_str.len() == 6
        {
            let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&color_str[0..=1], 16),
                u8::from_str_radix(&color_str[2..=3], 16),
                u8::from_str_radix(&color_str[4..=5], 16),
            ) else {
                writeln!(usb_serial, "invalid color").unwrap();
                continue;
            };
            let color = RGB8::new(r, g, b);
            writeln!(usb_serial, "setting color to: {color:X?}").unwrap();
            led.write(brightness([color].into_iter(), BRIGHTNESS))
                .unwrap();
        }
        // delay.delay_millis(500);
    }
}

type SpiExlusiveDevice<'a> =
    ExclusiveDevice<esp_hal::spi::master::Spi<'a, Blocking>, Output<'a>, NoDelay>;

#[must_use]
pub fn setup_display<'a, P, P2>(
    cs: P,
    dc: P2,
    spi: Spi<'a, Blocking>,
) -> Gc9a01<
    SPIInterface<SpiExlusiveDevice<'a>, Output<'a>>,
    DisplayResolution240x240,
    BufferedGraphics<DisplayResolution240x240>,
>
where
    P: OutputPin + 'a,
    P2: OutputPin + 'a,
{
    let spi_dev =
        ExclusiveDevice::new_no_delay(spi, Output::new(cs, Level::Low, OutputConfig::default()))
            .unwrap();
    let spi_device = SPIInterface::new(
        spi_dev,
        Output::new(dc, Level::Low, OutputConfig::default()),
    );

    Gc9a01::new(
        spi_device,
        DisplayResolution240x240,
        DisplayRotation::Rotate180,
    )
    .into_buffered_graphics()
}

const SIZE: Size = Size::new(10, 10);
static SPEED_MULTIPLIER: Mutex<RefCell<f32>> = Mutex::new(RefCell::new(1.0));

fn get_speed_mult() -> f32 {
    critical_section::with::<f32>(|cs| *SPEED_MULTIPLIER.borrow_ref_mut(cs))
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
pub fn bounce<SPI, DC, O: SmartLedsWrite>(
    display: &mut Gc9a01<
        SPIInterface<SPI, DC>,
        DisplayResolution240x240,
        BufferedGraphics<DisplayResolution240x240>,
    >,
    led: &mut O,
) -> !
where
    DC: embedded_hal::digital::OutputPin,
    SPI: SpiDevice,
    <O as SmartLedsWrite>::Color: From<RGB<u8>>,
    <O as SmartLedsWrite>::Error: Debug,
{
    let mut style = PrimitiveStyleBuilder::new()
        .stroke_color(Rgb565::WHITE)
        .stroke_width(1)
        .fill_color(Rgb565::CSS_BLUE_VIOLET)
        .build();

    // let mut point = Point::new(100, 100);
    let mut point = Vector2::new(170.0, 170.0);
    let mut speed_vector = Vector2::new(3.9, 5.0) * get_speed_mult();
    let mut rect = Rectangle::new(Point::from(point.map(|x| x.round() as i32)), SIZE);

    let mut bounce_counter: usize = 0;
    let mut buffer = ArrayString::<16>::from_str("0\n1.0x").unwrap();
    let circle = Circle::new(Point::new(5, 5), 230);
    let mut grace_period = false; 
    loop {
        display.clear();

        // FIXME there's a lot of floating point math which is definitely losing a lot of performance
        if let Some(anchor) = rect_not_in_circle(&rect, &circle) && !grace_period {
            grace_period = true;
            let anchor = Vector2::new(anchor.x, anchor.y);

            // color calc
            let color_rgb = {
                let scaled = (anchor.sum() as f32 / 460.0) * 255.0;
                let hue = scaled.round().clamp(0.0, 255.0) as u8;
                hsv2rgb(Hsv {
                    hue,
                    sat: u8::MAX,
                    val: u8::MAX,
                })
            };
            style.fill_color = Some(Rgb565::new(color_rgb.r, color_rgb.g, color_rgb.b));
            led.write(brightness([color_rgb].into_iter(), BRIGHTNESS))
                .unwrap();

            // bounce calc
            let r = {
                let d = speed_vector.cast::<f32>();
                let anchor_cast = anchor.add_scalar(-115).cast::<f32>();
                let n = Unit::try_new(anchor_cast, 0.0).unwrap();

                d - n.into_inner() * (2.0 * d.dot(&n))
            };
            speed_vector = r;
            bounce_counter += 1;
        } else {
            grace_period = false;
        }

        let speed_mult = get_speed_mult();
        point += speed_vector * speed_mult;
        buffer.clear();
        write!(&mut buffer, "{bounce_counter}\n{speed_mult:0.2}x").unwrap();
        // rounding here is good enough for accuracy
        rect.top_left = Point::from(point.map(|x| x.round() as i32));
        // _delay.delay_us(200);
        rect.draw_styled(&style, display).unwrap();
        Text::with_alignment(
            &buffer,
            Point { x: 120, y: 200 },
            MonoTextStyle::new(&PROFONT_14_POINT, Rgb565::WHITE),
            Alignment::Center,
        )
        .draw(display)
        .unwrap();
        display.flush().unwrap();
    }
}

fn rect_not_in_circle(rect: &Rectangle, circle: &Circle) -> Option<Point> {
    let points = [
        rect.anchor_point(AnchorPoint::TopLeft),
        rect.anchor_point(AnchorPoint::BottomLeft),
        rect.anchor_point(AnchorPoint::TopRight),
        rect.anchor_point(AnchorPoint::BottomRight),
    ];
    points.iter().find(|&&ptr| !circle.contains(ptr)).copied()
}

static ENC_A: Mutex<RefCell<Option<Input>>> = Mutex::new(RefCell::new(None));
static ENC_B: Mutex<RefCell<Option<Input>>> = Mutex::new(RefCell::new(None));

static PERIODIC_INT: Mutex<RefCell<Option<PeriodicTimer<Blocking>>>> =
    Mutex::new(RefCell::new(None));

static SW_COUNTER: Mutex<RefCell<i8>> = Mutex::new(RefCell::new(0));

static ENC_BTN: Mutex<RefCell<Option<Input>>> = Mutex::new(RefCell::new(None));

pub fn rotary_encoder(
    per_timg: TIMG0<'static>,
    sw_a: impl InputPin + 'static,
    sw_b: impl InputPin + 'static,
    btn_pin: impl InputPin + 'static,
    io_mux: IO_MUX,
) {
    let sw_a = Input::new(sw_a, InputConfig::default().with_pull(Pull::Up));
    let sw_b = Input::new(sw_b, InputConfig::default().with_pull(Pull::Up));

    let mut io = Io::new(io_mux);
    io.set_interrupt_handler(btn_handler);
    let mut btn = Input::new(btn_pin, InputConfig::default().with_pull(Pull::Up));

    let timg0 = TimerGroup::new(per_timg);
    let mut periodic = PeriodicTimer::new(timg0.timer0);
    periodic.set_interrupt_handler(rotary_handler);
    critical_section::with(|cs| {
        periodic.listen();
        periodic.start(Duration::from_micros(300)).unwrap();
        PERIODIC_INT.borrow_ref_mut(cs).replace(periodic);

        ENC_A.borrow_ref_mut(cs).replace(sw_a);
        ENC_B.borrow_ref_mut(cs).replace(sw_b);
        btn.listen(Event::FallingEdge);
        ENC_BTN.borrow_ref_mut(cs).replace(btn);
    });
}

fn gray_to_bin(sw_a: &Input, sw_b: &Input) -> i8 {
    match (sw_a.is_high(), sw_b.is_high()) {
        (false, false) => 0,
        (false, true) => 1,
        (true, true) => 2,
        (true, false) => 3,
    }
}

#[handler]
fn rotary_handler() {
    critical_section::with(|cs| {
        PERIODIC_INT
            .borrow_ref_mut(cs)
            .as_mut()
            .unwrap()
            .clear_interrupt();

        let (sw_a, sw_b) = (ENC_A.borrow_ref_mut(cs), ENC_B.borrow_ref_mut(cs));
        let (Some(sw_a), Some(sw_b)) = (sw_a.as_ref(), sw_b.as_ref()) else {
            return;
        };

        let pos = gray_to_bin(sw_a, sw_b);

        let mut pos_before = SW_COUNTER.borrow_ref_mut(cs);
        let diff = *pos_before - pos;

        match diff {
            -1 | 3 => {
                *pos_before = pos;
                *SPEED_MULTIPLIER.borrow_ref_mut(cs) += 0.1;
            }
            1 | -3 => {
                *pos_before = pos;
                *SPEED_MULTIPLIER.borrow_ref_mut(cs) -= 0.1;
            }
            _ => (),
        }
    });
}

pub fn button_int(btn_pin: impl InputPin + 'static, io_mux: IO_MUX) -> !
where {
    let mut io = Io::new(io_mux);
    io.set_interrupt_handler(btn_handler);
    let mut btn = Input::new(btn_pin, InputConfig::default().with_pull(Pull::Up));

    critical_section::with(|cs| {
        btn.listen(Event::FallingEdge);
        ENC_BTN.borrow_ref_mut(cs).replace(btn);
    });

    loop {}
}

#[handler]
fn btn_handler() {
    critical_section::with(|cs| {
        let mut button = ENC_BTN.borrow_ref_mut(cs);
        let Some(button) = button.as_mut() else {
            return;
        };

        if button.is_interrupt_set() {
            *SPEED_MULTIPLIER.borrow_ref_mut(cs) *= -1.0;
            // this isn't in the official example, wonder how many people that screwed up
            button.clear_interrupt();
        }
    });
}
