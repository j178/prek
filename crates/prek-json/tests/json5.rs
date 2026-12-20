use prek_json::{Dialect, Error, ErrorKind, check, validate};

#[test]
fn unquoted_names_follow_ecmascript_even_when_escaped() -> Result<(), Error> {
    check(
        r"{true: null, $x: 1, _: 2, 变量: 3, Ⅳ: 4, \u03b1\u200d2: 5, e\u0301: 6, é: 7}",
        Dialect::Json5,
    )?;
    // Digits and joiners are allowed only after the first character.
    for input in [
        r"{\u0030x:1}",
        r"{\u200c:1}",
        r"{x\u002d:1}",
        r"{\x61:1}",
        "{℘:1}",
    ] {
        assert!(check(input, Dialect::Json5).is_err(), "{input}");
    }
    Ok(())
}

#[test]
fn repeated_keys_must_respect_the_current_quote_style() {
    // A literal double quote is only valid inside the single-quoted name.
    let input = r#"[{'a"b':0},{"a"b":1}]"#;
    assert_eq!(
        check(input, Dialect::Json5).unwrap_err().kind,
        ErrorKind::ExpectedColon
    );
}

#[test]
fn equivalent_names_collide_across_all_three_key_styles() -> Result<(), Error> {
    for input in [
        r#"{a\u0062:1, "ab":2}"#,
        r"{'a\x62':1, ab:2}",
        r"{ab:1, '\ab':2}",
        "{'a\\\r\nb':1, ab:2}",
        "{ab:1, 'a\\\u{2028}b':2}",
    ] {
        validate(input, Dialect::Json5)?;
        let err = check(input, Dialect::Json5).unwrap_err();
        assert_eq!(err.kind, ErrorKind::DuplicateKey("ab".into()));
    }
    Ok(())
}

#[test]
fn line_separators_end_comments_but_are_allowed_in_strings() -> Result<(), Error> {
    for separator in ['\u{2028}', '\u{2029}'] {
        let input = format!("\u{feff}[\u{b}\u{c}// comment{separator}'{separator}',\u{2003}]");
        check(&input, Dialect::Json5)?;
        let err = check(&format!("// first{separator}  ?"), Dialect::Json5).unwrap_err();
        assert_eq!((err.line, err.column), (2, 3));
    }
    assert!(check("[\u{85}0]", Dialect::Json5).is_err());
    Ok(())
}

#[test]
fn extended_numbers_and_strings_are_exclusive_to_json5() -> Result<(), Error> {
    for input in [
        "[-.5, +.5E-2, 0., 5.e1, -0Xff, +0x1234567890123456789, NaN, -Infinity, +NaN]",
        r#"["\v\0\x41\猫", 'it\'s ok']"#,
        "\"\t\0\"",
    ] {
        check(input, Dialect::Json5)?;
        assert!(check(input, Dialect::Json).is_err());
        assert!(
            check(
                input,
                Dialect::Jsonc {
                    allow_trailing_commas: true
                }
            )
            .is_err()
        );
    }
    for input in [
        "+.",
        ".e2",
        "1.e",
        "0x",
        "-01",
        "0x1.1",
        "++1",
        "- NaN",
        "/* only */",
        r"'\01'",
        r"'\9'",
        r"'\x2'",
        "'a\nb'",
    ] {
        assert!(check(input, Dialect::Json5).is_err(), "{input:?}");
    }
    Ok(())
}
