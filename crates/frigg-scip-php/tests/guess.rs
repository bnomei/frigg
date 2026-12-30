//! Syntax and external-method filters for tentative PHP references.

use frigg_scip::{Guess, Language};
use frigg_scip_php::Php;

/// Square brackets delimit the open name in its source context.
fn is_likely(symbol: &str, name: &str, line: &str) -> bool {
    let (before, rest) = line.split_once('[').expect("a place");
    let (written, after) = rest.split_once(']').expect("the end of the place");
    let symbol = &format!("frigg php . . {symbol}");
    Php.can_guess(&Guess {
        symbol,
        name,
        before,
        written,
        after,
    })
}

#[test]
fn a_likely_use_is_written_like_what_the_symbol_is() {
    let kinds = [
        ("App/Order#ship().", "ship"),
        ("App/Order#$ship.", "ship"),
        ("App/Order#ship.", "ship"),
        ("App/ship#", "ship"),
        ("App/ship().", "ship"),
        ("`resources/views/ship.blade.php`/", "ship"),
    ];
    // Expected indices into `kinds`.
    let places = [
        ("$order->[ship]();", vec![0]),
        ("    ?->[ship] (1)", vec![0]),
        ("Order::[ship](...)", vec![0]),
        ("$order->[ship]", vec![1]),
        ("Order::[$ship]", vec![1]),
        ("Order::[ship]", vec![2]),
        ("function f([ship] $order)", vec![3]),
        ("return [ship]($order);", vec![3, 4]),
        ("[$ship]", vec![]),
        ("$order->[$ship]", vec![]),
        ("$order->[Ship]();", vec![]),
    ];
    for (line, wanted) in places {
        let found = kinds.iter().enumerate();
        let found = found.filter(|(_, (symbol, name))| is_likely(symbol, name, line));
        let found = found.map(|(number, _)| number).collect::<Vec<_>>();
        assert_eq!(found, wanted, "{line}");
    }
    assert!(is_likely("App/Größe#`$größe`.", "größe", "$x->[größe]"));
    assert!(is_likely(
        "`class@anonymous`#ship().",
        "ship",
        "$x->[ship]()"
    ));
}

#[test]
fn methods_of_packages_are_not_likely() {
    for name in ["setTimezone", "groupBy", "assertSessionHas", "startOfDay"] {
        let line = format!("$x->[{name}]()");
        assert!(!is_likely(&format!("App/Order#{name}()."), name, &line));
        // Method exclusions must not also suppress same-named properties.
        assert!(is_likely(
            &format!("App/Order#${name}."),
            name,
            &line.replace("()", "")
        ));
    }
}
