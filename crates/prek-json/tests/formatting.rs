use prek_json::{Dialect, Error, ErrorKind, FormatOptions, check};

#[test]
fn nested_sort_uses_decoded_names_and_preserves_unranked_order() -> Result<(), Error> {
    let options = FormatOptions {
        top_keys: vec!["id".to_owned(), "name".to_owned()],
        sort_keys: false,
        ..FormatOptions::default()
    };
    let input = r#"{"z":[],"name":"outer","a":[{"z":1,"name":2,"a":{},"\u0069d":3},{"z":5,"name":6}],"id":4}"#;
    let expected = r#"{
  "id": 4,
  "name": "outer",
  "z": [],
  "a": [
    {
      "id": 3,
      "name": 2,
      "z": 1,
      "a": {}
    },
    {
      "name": 6,
      "z": 5
    }
  ]
}
"#;
    assert_eq!(options.format(input)?, expected);
    assert!(options.is_formatted(expected)?);
    Ok(())
}

#[test]
fn checking_and_rewriting_agree_on_escapes_numbers_and_order() -> Result<(), Error> {
    let options = FormatOptions::default();
    let input = r#"{"\u03b2":[-0,1.50E02,3e-05],"a":"\/\u000b\u0008\t🐐"}"#;
    let expected = r#"{
  "a": "/\u000b\b\t\ud83d\udc10",
  "\u03b2": [
    -0,
    1.50e+02,
    3e-05
  ]
}
"#;
    assert_eq!(options.format(input)?, expected);
    assert!(options.is_formatted(expected)?);
    assert!(options.is_formatted(&expected.replace('\n', "\r"))?);
    for change in [
        expected.replace("1.50e+", "1.50E"),
        expected.replace(r"\ud83d\udc10", "🐐"),
        expected.replace(r"\u03b2", "A"),
        expected.trim_end().to_owned(),
    ] {
        assert!(!options.is_formatted(&change)?);
        assert_ne!(options.format(&change)?, change);
    }
    Ok(())
}

#[test]
fn a_layout_mismatch_does_not_hide_invalid_input() {
    let options = FormatOptions::default();
    let input = r#"[{},{"key":1,}]"#;
    let err = options.is_formatted(input).unwrap_err();
    assert_eq!(err.kind, ErrorKind::TrailingComma);
    assert_eq!(input.as_bytes()[err.offset], b',');
}

#[test]
fn formatting_bounds_indentation_growth_without_limiting_validation() -> Result<(), Error> {
    let options = FormatOptions::default();
    let input = format!("{}0{}", "[".repeat(127), "]".repeat(127));
    assert!(options.is_formatted(&options.format(&input)?)?);
    let deep = format!("[{input}]");
    check(&deep, Dialect::Json)?;
    assert_eq!(
        options.format(&deep).unwrap_err().kind,
        ErrorKind::NestingLimit
    );
    assert_eq!(
        options.is_formatted(&deep).unwrap_err().kind,
        ErrorKind::NestingLimit
    );
    Ok(())
}
