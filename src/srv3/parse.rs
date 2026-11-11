use std::{collections::HashMap, rc::Rc, str::FromStr};

use log::{log_once_state, warn, LogContext, LogOnceSet};
use quick_xml::{
    events::{attributes::Attributes, Event as XmlEvent},
    Error as XmlError,
};
use thiserror::Error;
use util::StringExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontStyle {
    MonospaceSerif = 1,
    Serif,
    MonospaceSansSerif,
    SansSerif,
    Fantasy,
    Cursive,
    SmallCaps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeType {
    None = 0,
    HardShadow = 1,
    Bevel = 2,
    Glow = 3,
    SoftShadow = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RubyPart {
    None,
    Base,
    Parenthesis,
    Ruby(RubyTextPart),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RubyTextPart {
    pub position: RubyPosition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RubyPosition {
    #[default]
    Alternate,
    Over,
    Under,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pen {
    pub font_size: u16,
    pub font_style: FontStyle,

    pub bold: bool,
    pub italic: bool,
    pub underline: bool,

    pub edge_type: EdgeType,
    pub edge_color: Option<u32>,

    pub ruby_part: RubyPart,

    pub foreground_color: u32,
    pub background_color: u32,
}

impl Pen {
    pub const DEFAULT: Self = Self {
        font_size: 100,
        font_style: FontStyle::SansSerif,
        bold: false,
        italic: false,
        underline: false,
        edge_type: EdgeType::None,
        edge_color: None,
        ruby_part: RubyPart::None,
        foreground_color: 0xFFFFFFFF,
        // The default opacity is 0.75 and ceil(0.75 * 255) = 0xC0
        // (CSS color components are rounded towards +∞).
        background_color: 0x080808C0,
    };
}

impl Default for Pen {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Point {
    TopLeft = 0,
    TopCenter = 1,
    TopRight = 2,
    MiddleLeft = 3,
    MiddleCenter = 4,
    MiddleRight = 5,
    BottomLeft = 6,
    BottomCenter = 7,
    BottomRight = 8,
}

#[derive(Debug, Clone)]
pub struct WindowPos {
    pub point: Point,
    pub x: u32,
    pub y: u32,
}

const DEFAULT_WINDOW_POS: WindowPos = WindowPos {
    point: Point::BottomCenter,
    x: 50,
    y: 100,
};

impl Default for WindowPos {
    fn default() -> Self {
        DEFAULT_WINDOW_POS.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeHint {
    // NOTE: ModeHint=0 is *not* the same as ModeHint=1 as some sources say.
    //       While experimenting with the `t` attribute on ruby I accidentally
    //       left in `mh="0"` and got different results.
    Default = 1,
    Scroll = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintDir {
    HorizontalLangDir = 0,
    HorizontalRtl = 1,
    // TODO: `2` would be `VerticalUpright` which sets `text-orientation: upright`
    VerticalMixed = 3,
}

impl PrintDir {
    pub(crate) fn is_vertical(self) -> bool {
        matches!(self, Self::VerticalMixed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDir {
    RightToLeft = 0,
    LeftToRight = 1,
}

#[derive(Debug, Clone, Copy)]
pub struct WindowStyle {
    pub mode_hint: ModeHint,
    pub print_dir: PrintDir,
    pub scroll_dir: ScrollDir,
}

const DEFAULT_WINDOW_STYLE: WindowStyle = WindowStyle {
    mode_hint: ModeHint::Default,
    print_dir: PrintDir::HorizontalLangDir,
    scroll_dir: ScrollDir::RightToLeft,
};

impl Default for WindowStyle {
    fn default() -> Self {
        DEFAULT_WINDOW_STYLE
    }
}

#[derive(Debug, Clone)]
pub struct Segment<'h> {
    pub pen: &'h Pen,
    pub time_offset: u32,
    pub text: Rc<str>,
}

#[derive(Debug)]
pub struct Event<'h> {
    pub time: u32,
    pub duration: u32,
    pub window_position: &'h WindowPos,
    pub window_style: &'h WindowStyle,
    pub window_id: Option<Box<str>>,
    pub segments: Vec<Segment<'h>>,
}

#[derive(Debug)]
pub struct Window<'h> {
    pub time: u32,
    pub duration: u32,
    pub position: &'h WindowPos,
    pub style: &'h WindowStyle,
}

type AnyError = Box<dyn std::error::Error + Send + Sync>;

// TODO: Subrandr parsing errors are currently not very useful,
//       they could be improved significantly.

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    InvalidStructure(&'static str),
    #[error("'{0}' element is missing an '{1}' attribute")]
    MissingAttribute(&'static str, &'static str),
    #[error(transparent)]
    InvalidXML(#[from] XmlError),
    #[error("Unexpected end-of-file")]
    UnexpectedEof,
}

macro_rules! match_attribute {
    ($log: expr, $attr: expr, $($key: literal($var: ident: $($type: tt)*) => $expr: expr,)+ else $other: pat => $else: expr $(,)?) => {
        match unsafe { std::str::from_utf8_unchecked($attr.key.0) } {
            $(
            $key => {
                let value = unsafe { std::str::from_utf8_unchecked(&$attr.value) };
                let $var: $($type)* = match_attribute!(@parse value, $($type)*, $key, $log);
                $expr
            },
            )*
            $other => $else
        }
    };
    (@parse $value: ident, &str, $key: literal, $log: expr) => {
        $value
    };
    (@parse $value: ident, $type: ty, $key: literal, $log: expr) => {
        match $value.parse() {
            Ok(value) => value,
            Err(error) => {
                warn!($log, concat!("Failed to parse attribute ", $key, " value {:?}: {}"), $value, error);
                continue;
            }
        }
    };
}

macro_rules! match_attributes {
    ($log: expr, $attrs: expr, $($tt: tt)*) => {
        let mut it = $attrs;
        while let Some(attr) = it.next().transpose().map_err(XmlError::from)? {
            match_attribute!($log, attr, $($tt)*)
        }
    };
}

#[repr(transparent)]
struct HexRGBColor(u32);

impl FromStr for HexRGBColor {
    type Err = AnyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let hex = s
            .strip_prefix("#")
            .ok_or("Hex color is missing a '#' prefix")?;

        if hex.len() != 6 {
            return Err("Hex color code does not consist of six characters".into());
        }

        Ok(Self(u32::from_str_radix(hex, 16)?))
    }
}

#[repr(transparent)]
struct Bool01(bool);

impl FromStr for Bool01 {
    type Err = AnyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim() {
            "0" => Self(false),
            "1" => Self(true),
            _ => return Err("Boolean values must be either '0' or '1'".into()),
        })
    }
}

impl FromStr for FontStyle {
    type Err = AnyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim() {
            "1" => Self::MonospaceSerif,
            "2" => Self::Serif,
            "3" => Self::MonospaceSansSerif,
            "0" | "4" => Self::SansSerif,
            "5" => Self::Fantasy,
            "6" => Self::Cursive,
            "7" => Self::SmallCaps,
            _ => return Err("Unknown font style".into()),
        })
    }
}

impl FromStr for EdgeType {
    type Err = AnyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim() {
            "0" => Self::None,
            "1" => Self::HardShadow,
            "2" => Self::Bevel,
            "3" => Self::Glow,
            "4" => Self::SoftShadow,
            _ => return Err("Unknown edge type".into()),
        })
    }
}

impl FromStr for RubyPart {
    type Err = AnyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim() {
            "0" => Self::None,
            "1" => Self::Base,
            "2" => Self::Parenthesis,
            "3" => Self::Ruby(RubyTextPart::default()),
            "4" => Self::Ruby(RubyTextPart {
                position: RubyPosition::Over,
            }),
            "5" => Self::Ruby(RubyTextPart {
                position: RubyPosition::Under,
            }),
            _ => return Err("Unknown ruby part".into()),
        })
    }
}

impl FromStr for Point {
    type Err = AnyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim() {
            "0" => Self::TopLeft,
            "1" => Self::TopCenter,
            "2" => Self::TopRight,
            "3" => Self::MiddleLeft,
            "4" => Self::MiddleCenter,
            "5" => Self::MiddleRight,
            "6" => Self::BottomLeft,
            "7" => Self::BottomCenter,
            "8" => Self::BottomRight,
            _ => return Err("Point number out of range".into()),
        })
    }
}

impl FromStr for ModeHint {
    type Err = AnyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim() {
            "1" => Self::Default,
            "2" => Self::Scroll,
            _ => return Err("Unknown mode hint".into()),
        })
    }
}

impl FromStr for PrintDir {
    type Err = AnyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim() {
            "0" => Self::HorizontalLangDir,
            "1" => Self::HorizontalRtl,
            "3" => Self::VerticalMixed,
            _ => return Err("Unknown print dir".into()),
        })
    }
}

impl FromStr for ScrollDir {
    type Err = AnyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim() {
            "0" => Self::RightToLeft,
            "1" => Self::LeftToRight,
            _ => return Err("Unknown scroll dir".into()),
        })
    }
}

fn parse_pen(
    log: &LogContext,
    attributes: Attributes,
    logset: &LogOnceSet,
) -> Result<(Box<str>, Pen), Error> {
    let mut result_id = None;
    let mut result = Pen::default();

    log_once_state!(in logset; unknown_pen_attribute);

    match_attributes! {
        log, attributes,
        "id"(id: &str) => {
            result_id = Some(id.into());
        },
        "fc"(color: HexRGBColor) => {
            result.foreground_color &= 0x000000FF;
            result.foreground_color |= color.0 << 8;
        },
        "fo"(opacity: u8) => {
            result.foreground_color &= 0xFFFFFF00;
            result.foreground_color |= opacity as u32;
        },
        "bc"(color: HexRGBColor) => {
            result.background_color &= 0x000000FF;
            result.background_color |= color.0 << 8;
        },
        "bo"(opacity: u8) => {
            result.background_color &= 0xFFFFFF00;
            result.background_color |= opacity as u32;
        },
        "ec"(color: HexRGBColor) => {
            result.edge_color = Some(color.0);
        },
        "sz"(size: u16) => {
            result.font_size = size;
        },
        "fs"(style: FontStyle) => {
            result.font_style = style;
        },
        "et"(et: EdgeType) => {
            result.edge_type = et;
        },
        "i"(value: Bool01) => {
            result.italic = value.0;
        },
        "b"(value: Bool01) => {
            result.bold = value.0;
        },
        "u"(value: Bool01) => {
            result.underline = value.0;
        },
        "rb"(value: RubyPart) => {
            result.ruby_part = value;
        },
        else other => {
            warn!(
                log, once(unknown_pen_attribute, other),
                "Unknown attribute encountered on pen: {other}",
            );
        }
    }

    match result_id {
        // TODO: This should be a warning only
        None => Err(Error::MissingAttribute("pen", "id")),
        Some(id) => Ok((id, result)),
    }
}

fn parse_wp(
    log: &LogContext,
    attributes: Attributes,
    logset: &LogOnceSet,
) -> Result<(Box<str>, WindowPos), Error> {
    let mut result_id = None;
    let mut result = WindowPos::default();

    log_once_state!(in logset; unknown_wp_attribute);

    match_attributes! {
        log, attributes,
        "id"(id: &str) => {
            result_id = Some(id.into());
        },
        "ap"(point: Point) => {
            result.point = point;
        },
        "ah"(x: u32) => {
            result.x = x;
        },
        "av"(y: u32) => {
            result.y = y;
        },
        else other => {
            warn!(
                log, once(unknown_wp_attribute, other),
                "Unknown attribute encountered on wp: {other}",
            );
        }
    }

    match result_id {
        None => Err(Error::MissingAttribute("wp", "id")),
        Some(id) => Ok((id, result)),
    }
}

fn parse_ws(
    log: &LogContext,
    attributes: Attributes,
    logset: &LogOnceSet,
) -> Result<(Box<str>, WindowStyle), Error> {
    let mut result_id = None;
    let mut result = WindowStyle::default();

    log_once_state!(in logset; unknown_ws_attribute);

    match_attributes! {
        log, attributes,
        "id"(id: &str) => {
            result_id = Some(id.into());
        },
        "mh"(mh: ModeHint) => {
            result.mode_hint = mh;
        },
        "pd"(pd: PrintDir) => {
            result.print_dir = pd;
        },
        "sd"(sd: ScrollDir) => {
            result.scroll_dir = sd;
        },
        else other => {
            warn!(
                log, once(unknown_ws_attribute, other),
                "Unknown attribute encountered on ws: {other}",
            );
        }
    }

    match result_id {
        None => Err(Error::MissingAttribute("ws", "id")),
        Some(id) => Ok((id, result)),
    }
}

#[derive(Debug)]
pub struct Head {
    pens: HashMap<Box<str>, Pen>,
    wps: HashMap<Box<str>, WindowPos>,
    wss: HashMap<Box<str>, WindowStyle>,
}

impl Head {
    fn empty() -> Self {
        Self {
            pens: HashMap::new(),
            wps: HashMap::new(),
            wss: HashMap::new(),
        }
    }
}

fn parse_head(
    log: &LogContext,
    reader: &mut quick_xml::Reader<&[u8]>,
    head: &mut Head,
) -> Result<(), Error> {
    let logset = LogOnceSet::new();
    log_once_state!(in &logset; unknown_elements_head);

    let mut depth = 0;
    loop {
        match reader.read_event()? {
            XmlEvent::Start(element) if depth == 0 => {
                match element.local_name().into_inner() {
                    // TODO: Warn on text content in pen or wp
                    b"pen" => {
                        let (id, pen) = parse_pen(log, element.attributes(), &logset)?;
                        head.pens.insert(id, pen);
                    }
                    b"wp" => {
                        let (id, wp) = parse_wp(log, element.attributes(), &logset)?;
                        head.wps.insert(id, wp);
                    }
                    b"ws" => {
                        let (id, ws) = parse_ws(log, element.attributes(), &logset)?;
                        head.wss.insert(id, ws);
                    }
                    name => {
                        warn!(
                            log,
                            once(unknown_elements_head, name),
                            "Unknown element encountered in head: {}",
                            unsafe { std::str::from_utf8_unchecked(name) }
                        );
                    }
                }
                depth += 1;
            }
            XmlEvent::Start(_) => (),
            XmlEvent::End(_) if depth > 0 => depth -= 1,
            XmlEvent::End(_) => break,
            XmlEvent::Empty(_) => unreachable!(),
            XmlEvent::Text(x)
                if depth > 0 || x.borrow().into_inner().iter().all(u8::is_ascii_whitespace) => {}
            XmlEvent::Text(_) | XmlEvent::CData(_) => {
                return Err(Error::InvalidStructure(
                    "Unrecognized text content inside head element",
                ));
            }
            XmlEvent::Comment(_) | XmlEvent::Decl(_) | XmlEvent::PI(_) | XmlEvent::DocType(_) => (),
            XmlEvent::Eof => return Err(Error::UnexpectedEof),
        }
    }

    Ok(())
}

#[derive(Debug)]
pub enum BodyElement<'h> {
    Event(Event<'h>),
    Window(Box<str>, Window<'h>),
}

pub struct BodyParser<'rs> {
    logset: LogOnceSet,
    // NOTE: this could borrow these but that would result in a weird API (currently)
    head: Head,
    reader: quick_xml::Reader<&'rs [u8]>,
}

impl<'rs> BodyParser<'rs> {
    pub fn read_next(&mut self, log: &LogContext) -> Result<Option<BodyElement<'_>>, Error> {
        log_once_state!(
            in &self.logset;
            unknown_attrs,
            unknown_body_elements,
            unknown_event_elements,
            unknown_segment_attrs,
            unknown_segment_elements,
            non_existant_pen,
            non_existant_wp,
            non_existant_ws,
            win_without_id
        );

        macro_rules! set_or_log {
            ($dst: expr, $map: expr, $id: expr, $log_id: expr, $what: literal) => {
                if let Some(value) = $map.get($id) {
                    $dst = value;
                } else {
                    warn!(
                        log,
                        once($log_id, $id),
                        concat!($what, " with ID {} does not exist but was referenced"),
                        $id
                    )
                }
            };
        }

        let mut current_event_pen = &Pen::DEFAULT;
        let mut current_segment_pen = current_event_pen;
        let mut current_segment_time_offset = 0;
        let mut current_text = String::new();
        let mut current = None;
        let mut depth = 0;
        loop {
            match self.reader.read_event()? {
                XmlEvent::Start(element) if depth == 0 => {
                    match element.local_name().into_inner() {
                        b"w" => {
                            let mut result_id = None;
                            let mut result = Window {
                                time: 0,
                                duration: u32::MAX,
                                position: &DEFAULT_WINDOW_POS,
                                style: &DEFAULT_WINDOW_STYLE,
                            };

                            match_attributes! {
                                log, element.attributes(),
                                "id"(id: &str) => {
                                    result_id = Some(id.into());
                                },
                                "t"(time: u32) => {
                                    result.time = time;
                                },
                                "d"(duration: u32) => {
                                    result.duration = duration;
                                },
                                "wp"(id: &str) => {
                                    set_or_log!(result.position, self.head.wps, id, non_existant_wp, "Window position");
                                },
                                "ws"(id: &str) => {
                                    set_or_log!(result.style, self.head.wss, id, non_existant_ws, "Window style");
                                },
                                else other => {
                                    warn!(
                                        log, once(unknown_attrs, other),
                                        "Unknown window attribute {other}"
                                    )
                                }
                            }

                            if let Some(id) = result_id {
                                current = Some(BodyElement::Window(id, result));
                            } else {
                                warn!(log, once(win_without_id), "Window missing id attribute");
                            }
                        }
                        b"p" => {
                            // time=0 and duration=0 are defaults YouTube uses
                            // duration=0 events should probably be stripped during conversion
                            // since they're effectively no-ops unless I'm missing some subtle behaviour
                            let mut result = Event {
                                time: 0,
                                duration: 0,
                                window_position: &DEFAULT_WINDOW_POS,
                                window_style: &DEFAULT_WINDOW_STYLE,
                                window_id: None,
                                segments: vec![],
                            };

                            current_event_pen = &Pen::DEFAULT;

                            match_attributes! {
                                log, element.attributes(),
                                "t"(time: u32) => {
                                    result.time = time;
                                },
                                "d"(duration: u32) => {
                                    result.duration = duration;
                                },
                                "p"(id: &str) => {
                                    set_or_log!(current_event_pen, self.head.pens, id, non_existant_pen, "Pen");
                                },
                                "wp"(id: &str) => {
                                    set_or_log!(result.window_position, self.head.wps, id, non_existant_wp, "Window position");
                                },
                                "ws"(id: &str) => {
                                    set_or_log!(result.window_style, self.head.wss, id, non_existant_ws, "Window style");
                                },
                                "w"(id: &str) => {
                                    result.window_id = Some(id.into());
                                },
                                else other => {
                                    warn!(
                                        log, once(unknown_attrs, other),
                                        "Unknown event attribute {other}"
                                    )
                                }
                            }

                            current = Some(BodyElement::Event(result));
                        }
                        name => {
                            warn!(
                                log,
                                once(unknown_body_elements, name),
                                "Unknown element encountered in body: {}",
                                unsafe { std::str::from_utf8_unchecked(name) }
                            );
                        }
                    }
                    depth += 1;
                }
                XmlEvent::Start(element) if depth == 1 => {
                    match element.local_name().into_inner() {
                        b"s" => {
                            if !current_text.is_empty() {
                                match &mut current {
                                    Some(BodyElement::Event(event)) => {
                                        event.segments.push(Segment {
                                            pen: current_event_pen,
                                            time_offset: current_segment_time_offset,
                                            text: current_text.take_into(),
                                        });
                                    }
                                    _ => {
                                        unreachable!("non-empty text with empty or Window current")
                                    }
                                }
                            }

                            current_segment_pen = current_event_pen;
                            current_segment_time_offset = 0;

                            match_attributes! {
                                log, element.attributes(),
                                "p"(id: &str) => {
                                    set_or_log!(current_segment_pen, self.head.pens, id, non_existant_pen, "Pen");
                                },
                                "t"(time_offset: u32) => {
                                    current_segment_time_offset = time_offset;
                                },
                                else other => {
                                    warn!(
                                        log, once(unknown_segment_attrs, other),
                                        "Unknown segment attribute {other}"
                                    );
                                }
                            }
                        }
                        _ if current.is_some() => {
                            warn!(
                                log,
                                once(unknown_event_elements, element.local_name().into_inner()),
                                "Unknown element encountered in event: {}",
                                unsafe {
                                    std::str::from_utf8_unchecked(element.local_name().into_inner())
                                }
                            );
                        }
                        _ => (),
                    }
                    depth += 1;
                }
                XmlEvent::Start(element) => {
                    if current.is_some() {
                        warn!(
                            log,
                            once(unknown_segment_elements, element.local_name().into_inner()),
                            "Unknown element encountered in segment: {}",
                            unsafe {
                                std::str::from_utf8_unchecked(element.local_name().into_inner())
                            }
                        );
                    }
                    depth += 1;
                }
                XmlEvent::End(_) if current.is_some() && depth == 2 => {
                    if let Some(BodyElement::Event(event)) = &mut current {
                        event.segments.push(Segment {
                            pen: current_segment_pen,
                            time_offset: current_segment_time_offset,
                            text: current_text.take_into(),
                        });
                    } else {
                        assert!(
                            current_text.is_empty(),
                            "non-empty `current_text` outside event"
                        );
                    }
                    depth = 1;
                }
                XmlEvent::End(_) if depth == 1 => {
                    if !current_text.is_empty() {
                        match &mut current {
                            Some(BodyElement::Event(event)) => {
                                event.segments.push(Segment {
                                    pen: current_event_pen,
                                    time_offset: current_segment_time_offset,
                                    text: current_text.take_into(),
                                });
                            }
                            _ => unreachable!("non-empty `current_text` outside event"),
                        }
                    }

                    if let Some(element) = current.take() {
                        return Ok(Some(element));
                    }

                    depth = 0;
                }
                XmlEvent::End(_) if depth > 0 => {
                    depth -= 1;
                }
                XmlEvent::End(_) => return Ok(None),
                XmlEvent::Empty(_) => unreachable!(),
                XmlEvent::Text(x) if current.is_some() && (depth > 0 && depth <= 2) => {
                    current_text.push_str(&x.unescape()?);
                }
                XmlEvent::Text(x)
                    if depth > 0 || x.borrow().into_inner().iter().all(u8::is_ascii_whitespace) => {
                }
                XmlEvent::Text(_) | XmlEvent::CData(_) => {
                    return Err(Error::InvalidStructure(
                        "Unrecognized text content inside body element",
                    ));
                }
                XmlEvent::Comment(_)
                | XmlEvent::Decl(_)
                | XmlEvent::PI(_)
                | XmlEvent::DocType(_) => (),
                XmlEvent::Eof => return Err(Error::UnexpectedEof),
            }
        }
    }
}

pub fn probe(text: &str) -> bool {
    text.contains("<timedtext") && text.contains("format=\"3\"")
}

pub fn parse<'s>(log: &LogContext, text: &'s str) -> Result<BodyParser<'s>, Error> {
    let mut reader = quick_xml::Reader::from_str(text);
    reader.config_mut().check_comments = false;
    reader.config_mut().expand_empty_elements = true;

    log_once_state!(unknown_toplevel_elements);

    loop {
        match reader.read_event()? {
            XmlEvent::Start(root) => {
                if root.local_name().into_inner() == b"timedtext" {
                    let format = root
                        .attributes()
                        .find_map(|attr| {
                            attr.map(|x| {
                                if x.key.into_inner() == b"format" {
                                    Some(x.value)
                                } else {
                                    None
                                }
                            })
                            .transpose()
                        })
                        .transpose()
                        .map_err(XmlError::from)?;
                    match format {
                        Some(x) if &*x == b"3" => break,
                        Some(_) => {
                            return Err(Error::InvalidStructure(
                                "Root element specifies unsupported version",
                            ));
                        }
                        None => {
                            return Err(Error::InvalidStructure(
                                "Root element lacks \"format\" attribute",
                            ));
                        }
                    }
                } else {
                    return Err(Error::InvalidStructure("Root element is not timedtext"));
                }
            }
            XmlEvent::End(_) | XmlEvent::Empty(_) => unreachable!(),
            XmlEvent::Text(x) if x.borrow().into_inner().iter().all(u8::is_ascii_whitespace) => (),
            XmlEvent::Text(_) | XmlEvent::CData(_) => {
                return Err(Error::InvalidStructure(
                    "Encountered content outside of a root element",
                ))
            }
            XmlEvent::Comment(_) | XmlEvent::Decl(_) | XmlEvent::PI(_) | XmlEvent::DocType(_) => (),
            XmlEvent::Eof => return Err(Error::UnexpectedEof),
        }
    }

    let mut has_head = true;
    let mut depth = 0;
    loop {
        match reader.read_event()? {
            XmlEvent::Start(element) if depth == 0 => {
                match element.local_name().into_inner() {
                    b"head" => break,
                    b"body" => {
                        has_head = false;
                        break;
                    }
                    name => {
                        warn!(
                            log,
                            once(unknown_toplevel_elements, name),
                            "Non-head element encountered: {}",
                            unsafe { std::str::from_utf8_unchecked(name) }
                        );
                    }
                }
                depth += 1;
            }
            XmlEvent::Start(_) => (),
            XmlEvent::End(_) if depth > 0 => depth -= 1,
            XmlEvent::End(_) => {
                return Err(Error::InvalidStructure(
                    "Encountered EOF before a head element",
                ))
            }
            XmlEvent::Empty(_) => unreachable!(),
            XmlEvent::Text(x)
                if depth > 0 || x.borrow().into_inner().iter().all(u8::is_ascii_whitespace) => {}
            XmlEvent::Text(_) | XmlEvent::CData(_) => {
                return Err(Error::InvalidStructure(
                    "Encountered content outside of a head or body element",
                ));
            }
            XmlEvent::Comment(_) | XmlEvent::Decl(_) | XmlEvent::PI(_) | XmlEvent::DocType(_) => (),
            XmlEvent::Eof => return Err(Error::UnexpectedEof),
        }
    }

    let mut head = Head::empty();
    if has_head {
        parse_head(log, &mut reader, &mut head)?;
    }

    if has_head {
        let mut depth = 0;
        loop {
            match reader.read_event()? {
                XmlEvent::Start(element) if depth == 0 => {
                    match element.local_name().into_inner() {
                        b"head" => {
                            return Err(Error::InvalidStructure("Head element encountered twice"))
                        }
                        b"body" => break,
                        name => {
                            warn!(
                                log,
                                once(unknown_toplevel_elements, name),
                                "Non-body element encountered: {}",
                                unsafe { std::str::from_utf8_unchecked(name) }
                            );
                        }
                    }
                    depth += 1;
                }
                XmlEvent::Start(_) => (),
                XmlEvent::End(_) if depth > 0 => depth -= 1,
                XmlEvent::End(_) => {
                    return Err(Error::InvalidStructure(
                        "Encountered EOF before a body element",
                    ))
                }
                XmlEvent::Empty(_) => unreachable!(),
                XmlEvent::Text(x)
                    if depth > 0 || x.borrow().into_inner().iter().all(u8::is_ascii_whitespace) => {
                }
                XmlEvent::Text(_) | XmlEvent::CData(_) => {
                    return Err(Error::InvalidStructure(
                        "Encountered content outside of a head or body element",
                    ));
                }
                XmlEvent::Comment(_)
                | XmlEvent::Decl(_)
                | XmlEvent::PI(_)
                | XmlEvent::DocType(_) => (),
                XmlEvent::Eof => return Err(Error::UnexpectedEof),
            }
        }
    }

    Ok(BodyParser {
        logset: LogOnceSet::new(),
        head,
        reader,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SegmentSpanKind {
    /// Segments created implicitly.
    Normal,
    /// Segments created by interior `<b>` tags.
    Bold,
    /// Segments created by interior `<i>` tags.
    Italic,
    /// Segments created by interior `<u>` tags.
    Underline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct InvalidSegmentXML;

pub(super) fn parse_segment_interior_xml(
    text: &str,
) -> Result<Vec<(Rc<str>, SegmentSpanKind)>, InvalidSegmentXML> {
    let mut reader = quick_xml::Reader::from_str(text);
    reader.config_mut().expand_empty_elements = true;
    reader.config_mut().check_end_names = true;

    let mut ignored_tag_depth = 0;
    let mut current_kind = SegmentSpanKind::Normal;
    let mut current_text = String::new();

    let mut result = Vec::new();
    loop {
        match reader.read_event() {
            // XML declarations are treated as an error.
            Ok(XmlEvent::Decl(_)) => return Err(InvalidSegmentXML),
            // Processing instructions are just ignored.
            Ok(XmlEvent::PI(_)) => continue,
            // <!DOCTYPE> is treated as an error.
            Ok(XmlEvent::DocType(_)) => return Err(InvalidSegmentXML),

            // Yep, we just ignore whitespace-only text nodes. Cool.
            // Does not apply to comments or cdata.
            Ok(XmlEvent::Text(text))
                // these seem like the only whitespace characters considered here
                if text.iter().all(|&b| matches!(b, b' ' | b'\r' | b'\n')) =>
            {
                continue
            }

            // Top-level comment text is appended straight into the result.
            // What even is a comment?
            Ok(XmlEvent::Comment(text)) if current_kind == SegmentSpanKind::Normal => {
                if !current_text.is_empty() {
                    result.push((current_text.take_into(), SegmentSpanKind::Normal));
                }

                let content = unsafe { std::str::from_utf8_unchecked(&text) };
                current_text.extend(content.chars().filter(|&x| x != '\n'));
                result.push((current_text.take_into(), SegmentSpanKind::Normal));
            }

            // Non-top-level comments are ignored.
            Ok(XmlEvent::Comment(_)) => {}

            // Tags inside other tags are ignored (but their content is not).
            Ok(XmlEvent::Start(_)) if current_kind != SegmentSpanKind::Normal => {
                ignored_tag_depth += 1;
            }
            Ok(XmlEvent::End(_)) if ignored_tag_depth > 0 => {
                ignored_tag_depth -= 1;
            }

            Ok(XmlEvent::Text(text)) => {
                let content = unsafe { std::str::from_utf8_unchecked(&text) };
                current_text.extend(content.chars().filter(|&x| x != '\n'));
            }

            Ok(XmlEvent::CData(cdata)) => {
                let content = unsafe { std::str::from_utf8_unchecked(&cdata) };
                current_text.extend(content.chars().filter(|&x| x != '\n'));
            }

            Ok(XmlEvent::Start(start)) => {
                current_kind = match start.name().into_inner() {
                    b"b" => SegmentSpanKind::Bold,
                    b"i" => SegmentSpanKind::Italic,
                    b"u" => SegmentSpanKind::Underline,
                    _ => return Err(InvalidSegmentXML),
                };

                if !current_text.is_empty() {
                    result.push((current_text.take_into(), SegmentSpanKind::Normal));
                };
            }
            Ok(XmlEvent::End(_)) => {
                // Note that even empty tags emit segments here, hence no `is_empty` check.
                result.push((
                    current_text.take_into(),
                    std::mem::replace(&mut current_kind, SegmentSpanKind::Normal),
                ));
            }

            Ok(XmlEvent::Empty(_)) => unreachable!(), // expand_empty_elements = true

            // Unclosed tags are an error.
            Ok(XmlEvent::Eof) if current_kind != SegmentSpanKind::Normal => return Err(InvalidSegmentXML),

            Ok(XmlEvent::Eof) => {
                assert_eq!(ignored_tag_depth, 0);
                assert_eq!(current_kind, SegmentSpanKind::Normal);

                if !current_text.is_empty() {
                    result.push((current_text.take_into(), SegmentSpanKind::Normal));
                } else {
                    return Ok(result);
                }
            }

            Err(_) => return Err(InvalidSegmentXML),
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn interior_xml() {
        assert_eq!(
            parse_segment_interior_xml("<b>bold</b>"),
            Ok(vec![(Rc::from("bold"), SegmentSpanKind::Bold)])
        );

        assert_eq!(
            parse_segment_interior_xml("normal <b>bold</b> normal"),
            Ok(vec![
                (Rc::from("normal "), SegmentSpanKind::Normal),
                (Rc::from("bold"), SegmentSpanKind::Bold),
                (Rc::from(" normal"), SegmentSpanKind::Normal),
            ])
        );

        assert_eq!(
            parse_segment_interior_xml("normal <u>under<abc>line</abc></u> normal"),
            Ok(vec![
                (Rc::from("normal "), SegmentSpanKind::Normal),
                (Rc::from("underline"), SegmentSpanKind::Underline),
                (Rc::from(" normal"), SegmentSpanKind::Normal),
            ])
        );

        assert_eq!(
            parse_segment_interior_xml("hi <!--what even is a comment--> you"),
            Ok(vec![
                (Rc::from("hi "), SegmentSpanKind::Normal),
                (Rc::from("what even is a comment"), SegmentSpanKind::Normal),
                (Rc::from(" you"), SegmentSpanKind::Normal),
            ])
        );

        assert_eq!(
            parse_segment_interior_xml("<b><!--comment in tag--></b>"),
            Ok(vec![(Rc::from(""), SegmentSpanKind::Bold)])
        );

        assert_eq!(
            parse_segment_interior_xml("<i/>"),
            Ok(vec![(Rc::from(""), SegmentSpanKind::Italic)])
        );

        assert_eq!(
            parse_segment_interior_xml(" \r\n<!--\r \n--><![CDATA[\n \r]]>"),
            Ok(vec![
                (Rc::from("\r "), SegmentSpanKind::Normal),
                (Rc::from(" \r"), SegmentSpanKind::Normal),
            ])
        );

        assert!(parse_segment_interior_xml("<b>unclosed").is_err());
        assert!(parse_segment_interior_xml("unclosed</b>").is_err());
        assert!(parse_segment_interior_xml("<f>bad name</f>").is_err());
        assert!(parse_segment_interior_xml("<u>mismatched end</i>").is_err());
        assert!(parse_segment_interior_xml("<!DOCTYPE abcd>").is_err());
        assert!(parse_segment_interior_xml("<?xml?>").is_err());
        assert_eq!(parse_segment_interior_xml("<?notxml?>"), Ok(vec![]));
    }
}
