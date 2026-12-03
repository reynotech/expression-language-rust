//! Compiled PHP: the namespace is `hash('xxh128', $methods)` for every input size
//! class of XXH3 (vectors checked with PHP 8.5), and a variable called `this` is
//! renamed wherever it appears, since PHP cannot assign `$this`.

use expression_language::compiled::{CompiledExpressionLanguage, CompiledExpressions};
use expression_language::*;

fn precompile(expressions: &[String]) -> CompiledExpressions {
    CompiledExpressionLanguage::new(ExpressionLanguage::new())
        .precompile(expressions.iter().map(String::as_str))
}

#[test]
fn namespace_hash_matches_php_xxh128_for_every_size_class() {
    // (number of expressions, padding of each literal, bytes hashed, namespace suffix)
    #[rustfmt::skip]
    let vectors: &[(usize, usize, usize, &str)] = &[
        (1, 0, 100, "3e4157752b3d063a"),
        (1, 27, 127, "f2806712fe7ec969"),
        (1, 28, 128, "6d99c7a7f250b71e"),
        (1, 29, 129, "5f666e4537687899"),
        (1, 80, 180, "da3aab1613a52bda"),
        (1, 140, 240, "aa4a1933295cf17f"),
        (1, 141, 241, "78cfa464ff952d94"),
        (1, 200, 300, "24dca3757bf6e122"),
        (1, 412, 512, "576a6bea73c60df6"),
        (1, 923, 1023, "38eb2f676f12c7dc"),
        (1, 924, 1024, "3c714a8a27784e80"),
        (1, 925, 1025, "f2b4cd4da62a9a8f"),
        (1, 1399, 1499, "6f4797583f89d571"),
        (10, 3, 1039, "5ac1c2fd13b86e99"),
        (39, 3, 4113, "1cac6db2ed1ff04f"),
    ];
    for &(count, padding, length, hash) in vectors {
        let expressions: Vec<String> = (0..count)
            .map(|i| format!("'{}{}'", i, "x".repeat(padding)))
            .collect();
        let code = precompile(&expressions).php_code().to_owned();
        let open = "final class CompiledExpressions\n    {\n";
        let start = code.find(open).unwrap() + open.len();
        let end = code.rfind("    }\n}\n\nreturn [").unwrap();
        assert_eq!(end - start, length, "{count}x{padding}");
        assert!(
            code.contains(&format!("namespace ExpressionLanguage{hash};")),
            "{count}x{padding}"
        );
    }
}

#[test]
fn nothing_to_compile_produces_no_code() {
    let compiled = precompile(&[]);
    assert!(compiled.is_empty());
    assert_eq!(compiled.len(), 0);
}

#[test]
fn a_this_variable_is_renamed_everywhere() {
    // (expression, compiled return statement)
    let cases = [
        ("!this", "return (!$this_);"),
        ("-this + 1", "return ((-$this_) + 1);"),
        ("this ? this : 2", "return (($this_) ? ($this_) : (2));"),
        ("x ?: this", "return (($x) ?: ($this_));"),
        ("this ? 1 : this", "return (($this_) ? (1) : ($this_));"),
        ("this ?? 3", "return (($this_) ?? (3));"),
        ("x ?? this", "return (($x) ?? ($this_));"),
        (
            "[this, {a: this}]",
            "return [0 => $this_, 1 => [\"a\" => $this_]];",
        ),
        ("{(this): 1}", "return [$this_ => 1];"),
        ("this.name", "return $this_->name;"),
        ("x[this]", "return $x[$this_];"),
        ("this.get(this)", "return $this_->get($this_);"),
        ("max(this, 2)", "return \\max($this_, 2);"),
    ];
    for (expression, statement) in cases {
        let compiled = precompile(&[expression.to_owned()]);
        let code = compiled.php_code();
        assert!(code.contains(statement), "{expression}: {code}");
        assert!(
            code.contains("$this_ = $values['this'] ?? null;"),
            "{expression}: {code}"
        );
    }
}

#[test]
fn the_replacement_name_avoids_existing_variables() {
    let compiled = precompile(&["this_ + this".to_owned()]);
    let code = compiled.php_code();
    assert!(
        code.contains("$this_ = $values['this_'] ?? null;"),
        "{code}"
    );
    assert!(
        code.contains("$this__ = $values['this'] ?? null;"),
        "{code}"
    );
    assert!(code.contains("return ($this_ + $this__);"), "{code}");
}
