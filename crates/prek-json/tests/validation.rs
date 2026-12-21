use prek_json::{Dialect, Error, ErrorKind, check, validate};

#[test]
fn trailing_comma_points_to_the_comma_across_line_endings() {
    for newline in ["\n", "\r\n", "\r"] {
        let input = format!("{{{newline}  \"x\": 1,{newline}  \"键\": 42,{newline}{newline}}}");
        let err = validate(&input, Dialect::Json).unwrap_err();
        assert_eq!(err.kind, ErrorKind::TrailingComma);
        assert_eq!((err.line, err.column), (3, 12));
        assert_eq!(input.as_bytes()[err.offset], b',');
    }
}

#[test]
fn duplicate_policy_compares_decoded_names_in_each_object() -> Result<(), Error> {
    // Exercise a parent and siblings large enough to switch to hashed lookup.
    let fields = (0..24)
        .map(|i| format!(r#""field{i}":{i}"#))
        .collect::<Vec<_>>()
        .join(",");
    let children = format!("[{{{fields}}},{{{fields}}}]");
    let valid = format!(r#"{{"field0":{children},"field1":0}}"#);
    check(&valid, Dialect::Json)?;

    let escaped = fields.replace("field0", r"field\u0030");
    for input in [
        // A new key after a long matching prefix still conflicts with an earlier key.
        format!(r#"[{{{fields}}},{{{fields}}},{{{fields},"field\u0030":0}}]"#),
        format!(r#"{{{fields},"children":{children},"field\u0030":0}}"#),
        format!(r#"{{{escaped},"field0":0}}"#),
        format!(r#"{{{escaped},"fie\u006cd0":0}}"#),
        format!(r#"{{"field0":{children},"field\u0030":0}}"#),
        format!(r#"{{"field\u0030":0,{fields}}}"#),
    ] {
        validate(&input, Dialect::Json)?;
        let err = check(&input, Dialect::Json).unwrap_err();
        assert_eq!(err.kind, ErrorKind::DuplicateKey("field0".to_owned()));
        assert_eq!(input.as_bytes()[err.offset], b'"');
    }
    Ok(())
}

#[test]
fn repeated_keys_stay_scoped_when_objects_diverge() -> Result<(), Error> {
    // A longer name is distinct, and a shorter object can omit earlier keys.
    check(
        r#"[{"id":1,"name":2},{"id":2,"names":3,"name":4},{"id":3},{"id":{"id":4},"name":5}]"#,
        Dialect::Json,
    )?;

    // A nested object's keys must not replace the parent's matched prefix.
    let input = r#"[{"id":1,"name":2},{"id":{"other":1,"id":2},"other":0,"\u0069d":3}]"#;
    let err = check(input, Dialect::Json).unwrap_err();
    assert_eq!(err.kind, ErrorKind::DuplicateKey("id".into()));
    assert_eq!(&input[err.offset..], r#""\u0069d":3}]"#);
    Ok(())
}

#[test]
fn numbers_are_validated_without_rounding_or_range_limits() -> Result<(), Error> {
    validate(
        "[-0,0.0,1E+400,-2.001e-999999,18446744073709551616]",
        Dialect::Json,
    )?;
    for input in [
        "-", "00", "-01", "1.", "1e", "1.e2", "2E+", "-.0", "NaN", "Infinity",
    ] {
        assert!(validate(input, Dialect::Json).is_err(), "{input}");
    }
    Ok(())
}

#[test]
fn string_values_validate_escapes_even_when_no_decoding_is_needed() -> Result<(), Error> {
    validate(
        r#"["\u0000","\uD800\uDC00","\udbff\udfff","\"\\\/\b\f\n\r\t"]"#,
        Dialect::Json,
    )?;
    for input in [
        r#""\ud800""#,
        r#""\udc00""#,
        r#""\ud800\u1234""#,
        r#""\u0x00""#,
        r#""\x20""#,
        r#""\""#,
    ] {
        assert!(validate(input, Dialect::Json).is_err(), "{input}");
    }
    Ok(())
}

#[test]
fn malformed_hex_escapes_point_to_the_first_invalid_digit_or_eof() {
    for (dialect, prefix, rest) in [
        (Dialect::Json, r#""\u0061\u"#, r#"g000""#),
        (Dialect::Json, r#""\ud83d\udc"#, r#"猫""#),
        (Dialect::Json, r#""\u00"#, ""),
        (Dialect::Json5, r"'\x41\xF", "z'"),
    ] {
        let input = format!("{prefix}{rest}");
        let err = check(&input, dialect).unwrap_err();
        assert_eq!(err.kind, ErrorKind::InvalidUnicode, "{input}");
        assert_eq!(err.offset, prefix.len(), "{input}");
    }
}

#[test]
fn jsonc_only_allows_comments_between_tokens() -> Result<(), Error> {
    let jsonc = Dialect::Jsonc {
        allow_trailing_commas: false,
    };
    check("// settings\r/* no values */", jsonc)?;
    let input = "[1,\t// last element\r\n/* note */ ]";
    let err = check(input, jsonc).unwrap_err();
    assert_eq!((err.kind, err.offset), (ErrorKind::TrailingComma, 2));
    check(
        input,
        Dialect::Jsonc {
            allow_trailing_commas: true,
        },
    )?;

    for invalid in ["t/**/rue", "1/**/2", "[,]", "{,}", "1/*/", "/* missing end"] {
        assert!(check(invalid, jsonc).is_err(), "{invalid}");
    }
    Ok(())
}

#[test]
fn comments_do_not_change_json_string_or_number_syntax() -> Result<(), Error> {
    let jsonc = Dialect::Jsonc {
        allow_trailing_commas: false,
    };
    let input = r#"{"value": /* large */ 1e400}"#;
    check(input, jsonc)?;
    assert!(check(input, Dialect::Json).is_err());
    for invalid in ["\"a\nb\"", "\"a\tb\"", "[1,\u{a0}2]"] {
        assert!(check(invalid, jsonc).is_err(), "{invalid:?}");
    }
    Ok(())
}
