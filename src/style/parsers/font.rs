//! Properties from the [css-fonts](https://drafts.csswg.org/css-fonts-4/#basic-font-props) spec.
use util::{
    math::{I16Dot16, I26Dot6},
    rc::Rc,
    StringExt,
};

use super::*;
use crate::{
    csssyn::token::*,
    style::computed::{FontFamily, FontFeatureSettings, FontSlant, GenericFontFamily},
    text::OpenTypeTag,
};

fn get_old_style_generic_family(ident_value: &str) -> Option<GenericFontFamily> {
    // https://drafts.csswg.org/css-fonts-4/#typedef-generic-font-complete
    const COMPLETE: &[(&str, GenericFontFamily)] = &[
        ("serif", GenericFontFamily::Serif),
        ("sans-serif", GenericFontFamily::SansSerif),
        ("system-ui", GenericFontFamily::SystemUi),
        ("cursive", GenericFontFamily::Cursive),
        ("fantasy", GenericFontFamily::Fantasy),
        ("math", GenericFontFamily::Math),
        ("monospace", GenericFontFamily::Monospace),
    ];

    find_by_first_n_bytes::<2, _>(COMPLETE, ident_value.chars()).copied()
}

fn parse_new_style_generic_family(ident: Ident) -> Result<GenericFontFamily, ParseError> {
    // https://drafts.csswg.org/css-fonts-4/#typedef-generic-font-script-specific
    const NEW_STYLE_FAMILIES: &[(&str, GenericFontFamily)] = &[
        ("fangsong", GenericFontFamily::Fangsong),
        ("kai", GenericFontFamily::Kai),
        ("khmer-mul", GenericFontFamily::KhmerMul),
        ("nastaliq", GenericFontFamily::Nastaliq),
    ];

    find_by_first_n_bytes::<2, _>(NEW_STYLE_FAMILIES, ident.value().unescape_iter())
        .copied()
        .ok_or_else(|| ParseError::new(ident, "unknown functional generic family"))
}

fn find_by_first_n_bytes<'a, const N: usize, R>(
    list: &'a [(&str, R)],
    ident: impl Iterator<Item = char>,
) -> Option<&'a R> {
    fn to_ascii_u8(x: char) -> Option<u8> {
        x.is_ascii().then_some(x as u8)
    }

    let mut ident_it = ident.map(|c| c.to_ascii_lowercase());
    let mut first_n = [0; N];
    for i in first_n.iter_mut() {
        *i = ident_it.next().and_then(to_ascii_u8)?;
    }

    let (candidate, result) = list
        .iter()
        .find(|(name, _)| name.as_bytes().starts_with(&first_n))?;

    candidate[N..].chars().eq(ident_it).then_some(result)
}

// https://drafts.csswg.org/css-fonts-4/#font-family-prop
pub(super) fn take_font_family(stream: &mut ParseStream) -> Result<Rc<[FontFamily]>, ParseError> {
    let mut result = Vec::new();

    let mut current = String::new();
    loop {
        if stream.peek(LitString) {
            current.extend(stream.parse::<LitString>()?.value().unescape_iter());
            result.push(FontFamily::Name(current.take_into()));
        } else if stream.peek("generic(") {
            let functional = stream.parse::<FunctionalNotation>()?;
            let name = parse_cursor::<Ident>(functional.content())?;
            result.push(FontFamily::Generic(parse_new_style_generic_family(name)?))
        } else {
            loop {
                let first = current.is_empty();
                if !first {
                    current.push(' ');
                }

                if stream.peek(Ident) {
                    current.extend(stream.parse::<Ident>()?.value().unescape_iter());
                } else {
                    return Err(stream.lookahead_error());
                }

                if stream.peek(End) || stream.peek(Token![,]) {
                    if first {
                        if let Some(generic) = get_old_style_generic_family(&current) {
                            current.clear();
                            result.push(FontFamily::Generic(generic));
                            break;
                        }
                    }
                    result.push(FontFamily::Name(current.take_into()));
                    break;
                }
            }
        }

        if stream.peek(End) {
            return Ok(result.into());
        }

        if !stream.peek_skip(Token![,]) {
            return Err(stream.lookahead_error());
        }
    }
}

// https://drafts.csswg.org/css-fonts-4/#font-weight-prop
// `bolder` and `lighter` relative keywords omitted
pub(super) fn take_font_weight(stream: &mut ParseStream) -> Result<I16Dot16, ParseError> {
    Ok(if stream.peek_skip("normal") {
        I16Dot16::new(400)
    } else if stream.peek_skip("bold") {
        I16Dot16::new(700)
    } else if stream.peek(Number) {
        let number = stream.parse::<Number>()?;
        let value = number.value().to_f64();
        if !(1.0..=1000.0).contains(&value) {
            return Err(ParseError::new(
                number,
                "weight outside allowed range [1, 1000]",
            ));
        }
        I16Dot16::from_f64(value)
    } else {
        return Err(stream.lookahead_error());
    })
}

// https://drafts.csswg.org/css-fonts-4/#font-size-prop
// TODO: consider relative sizes and length-percentage
pub(super) fn take_font_size(stream: &mut ParseStream) -> Result<I26Dot6, ParseError> {
    let length = length::take_length_in_range(stream, length::LengthRange::NONNEGATIVE)?;
    Ok(length.to_unscaled_pixels())
}

// https://drafts.csswg.org/css-fonts-4/#font-style-prop
// TODO: Most variants left unimplemented
pub(super) fn take_font_style(stream: &mut ParseStream) -> Result<FontSlant, ParseError> {
    Ok(if stream.peek_skip("normal") {
        FontSlant::Regular
    } else if stream.peek_skip("italic") {
        FontSlant::Italic
    } else {
        return Err(stream.lookahead_error());
    })
}

// https://drafts.csswg.org/css-fonts-4/#propdef-font-feature-settings
pub(super) fn take_font_feature_settings(
    stream: &mut ParseStream,
) -> Result<FontFeatureSettings, ParseError> {
    let mut result = FontFeatureSettings::empty();

    if !stream.peek_skip("normal") {
        loop {
            let tag: FontFeatureSetting = stream.parse()?;

            result.set(
                tag.tag,
                match tag.value {
                    Some(FontFeatureValue::Integer(v)) => v,
                    Some(FontFeatureValue::On) | None => 1,
                    Some(FontFeatureValue::Off) => 0,
                },
            );

            if stream.peek(End) {
                break;
            }
        }
    }

    Ok(result)
}

// https://www.w3.org/TR/css-fonts-4/#feature-tag-value
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FontFeatureSetting {
    pub tag: OpenTypeTag,
    pub value: Option<FontFeatureValue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontFeatureValue {
    Integer(u32),
    On,
    Off,
}

impl Parse<'_> for FontFeatureSetting {
    fn parse(stream: &mut ParseStream) -> Result<Self, ParseError> {
        let string = stream.parse::<LitString>()?;
        let name = string.value().to_string();
        let Some(ascii_bytes) = <[u8; 4]>::try_from(name.as_bytes())
            .ok()
            .filter(|b| b.iter().all(|b| (0x20..0x7E).contains(b)))
        else {
            return Err(ParseError::new(
                string,
                "OpenType tag must consist of exactly four ASCII characters",
            ));
        };
        let tag = OpenTypeTag::from_bytes(ascii_bytes);

        let value = if stream.peek(LitInt) {
            let int = stream.parse::<LitInt>()?;
            Some(FontFeatureValue::Integer(int.to_u32().ok_or_else(
                || ParseError::new(string, "OpenType tag value outside allowed range [0, 2^32)"),
            )?))
        } else if stream.peek_skip("on") {
            Some(FontFeatureValue::On)
        } else if stream.peek_skip("off") {
            Some(FontFeatureValue::Off)
        } else {
            None
        };

        Ok(FontFeatureSetting { tag, value })
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::style::computed::font_families;

    fn compute_as_font_family(source: &str) -> Result<Rc<[FontFamily]>, ParseError> {
        test_parse_and_compute_str::<ComputedFontFamily>(source, take_font_family)
    }

    #[test]
    fn font_family() {
        assert_eq!(
            compute_as_font_family(r#"Ahem, Noto Sans"#).unwrap(),
            font_families![b"Ahem", b"Noto Sans"]
        );

        assert!(compute_as_font_family(r#"Ahem,"#).is_err());

        // https://drafts.csswg.org/css-fonts-4/#ex-no-unquoted-punctuation
        assert!(compute_as_font_family(r#"Red/Black, sans-serif"#).is_err());
        assert!(compute_as_font_family(r#""Lucida" Grande, sans-serif"#).is_err());
        assert!(compute_as_font_family(r#"Ahem!, sans-serif"#).is_err());
        assert!(compute_as_font_family(r#"test@foo, sans-serif"#).is_err());
        assert!(compute_as_font_family(r#"#POUND, sans-serif"#).is_err());
        assert!(compute_as_font_family(r#"Hawaii 5-0, sans-serif"#).is_err());

        // https://drafts.csswg.org/css-fonts-4/#ex-best-quote
        assert_eq!(
            compute_as_font_family(r#""New Century Schoolbook", serif"#).unwrap(),
            font_families![b"New Century Schoolbook", Serif]
        );
        assert_eq!(
            compute_as_font_family(r#"'21st Century', fantasy"#).unwrap(),
            font_families![b"21st Century", Fantasy]
        );
    }

    #[test]
    fn font_family_generic() {
        assert_eq!(
            compute_as_font_family(
                r#"serif, sans-serif, system-ui, cursive, fantasy, math, monospace"#
            )
            .unwrap(),
            font_families![Serif, SansSerif, SystemUi, Cursive, Fantasy, Math, Monospace]
        );

        assert_eq!(
            compute_as_font_family(
                r#"generic(fangsong), generic(kai), generic(khmer-mul), generic(nastaliq)"#
            )
            .unwrap(),
            font_families![Fangsong, Kai, KhmerMul, Nastaliq]
        );

        assert_eq!(
            compute_as_font_family(r#"mono"#).unwrap(),
            font_families![b"mono"]
        );
        assert!(compute_as_font_family(r#"generic(kaii)"#).is_err());
        assert_eq!(
            compute_as_font_family(r#"sans-serif Deluxe"#).unwrap(),
            font_families![b"sans-serif Deluxe"]
        );
    }

    fn compute_as_font_feature_settings(source: &str) -> Result<FontFeatureSettings, ParseError> {
        test_parse_and_compute_str::<ComputedFontFeatureSettings>(
            source,
            take_font_feature_settings,
        )
    }

    #[test]
    fn font_feature_settings() {
        assert_eq!(
            compute_as_font_feature_settings(r#"'ruby' 12 "silf" off "ab\63 d" 'AAAA' on"#)
                .unwrap(),
            {
                let mut result = FontFeatureSettings::empty();
                result.set(OpenTypeTag::FEAT_RUBY, 12);
                result.set(OpenTypeTag::from_bytes(*b"silf"), 0);
                result.set(OpenTypeTag::from_bytes(*b"abcd"), 1);
                result.set(OpenTypeTag::from_bytes(*b"AAAA"), 1);
                result
            }
        )
    }
}
