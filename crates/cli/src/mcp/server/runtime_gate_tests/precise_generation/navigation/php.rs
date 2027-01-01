//! PHP and Blade navigation across framework conventions. A quoted route action or
//! view include can identify a declaration where an ordinary string cannot.

use super::*;

#[test]
fn symbol_targets_identify_php_properties_and_blade_templates() {
    let files = [
        (
            "composer.json",
            r#"{"autoload":{"psr-4":{"App\\":"app/"}}}"#,
        ),
        (
            "app/View/Components/Modal.php",
            r"<?php namespace App\View\Components; class Modal {}",
        ),
        (
            "app/Cart.php",
            "<?php\n#[Lazy]\nclass Cart {\n    public $total;\n    function total() { return $this->total; }\n}\nnew Cart();\n",
        ),
        (
            "app/Orders.php",
            "<?php class Orders { public function total() {} }",
        ),
        (
            "routes/web.php",
            "<?php Route::get('/', [Orders::class, 'total'])->name('total');",
        ),
        (
            "app/Provider.php",
            "<?php class Provider { function boot() {\n    Money::macro('showPrice', function () {});\n} }",
        ),
        ("app/Views.php", "<?php Blade::directive('icon', $render);"),
        (
            "resources/views/cart.blade.php",
            "@include('cart.summary')\n<span>@icon('cart')</span>\n    @yield('cart-title')\n<x-modal>\n</x-modal>\n<x-tip />\n@pushOnce('scripts')\n@endPushOnce\n",
        ),
        (
            "resources/views/components/tip.blade.php",
            "<b class=\"tip\" />",
        ),
        (
            "resources/views/cart/summary.blade.php",
            "<div>Summary</div>\n",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "'total'".into(),
                    ..Default::default()
                })),
            )
            .expect("quoted action and route name")
            .0
            .matches;
        assert_eq!(hits.len(), 2);
        for (index, hit) in hits.into_iter().enumerate() {
            let result =
                runtime.block_on(server.go_to_definition(Parameters(GoToDefinitionParams {
                    target: hit.target_ref,
                    ..Default::default()
                })));
            let action = result.is_ok_and(|answer| {
                answer
                    .0
                    .matches
                    .iter()
                    .any(|m| m.path == "app/Orders.php" && m.symbol == "total")
            });
            assert_eq!(action, index == 0, "only the callable names a method");
        }
        let label = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "showPrice".into(),
                    ..Default::default()
                })),
            )
            .expect("macro name")
            .0;
        for (tool, answer) in
            navigation_answers(server, &json!({"target": label.matches[0].target_ref}))
        {
            assert_eq!(answer["target_selection"]["status"], "unresolved", "{tool}");
            assert_eq!(answer["matches"], json!([]), "{tool}");
        }
        for (name, path, line) in [
            ("Cart", "app/Cart.php", 7),
            ("$total", "app/Cart.php", 5),
            ("cart.summary", "resources/views/cart.blade.php", 1),
            ("tip", "resources/views/cart.blade.php", 6),
            ("components.tip", "resources/views/cart.blade.php", 6),
        ] {
            let search = SearchSymbolParams {
                query: name.to_owned(),
                ..Default::default()
            };
            let found = runtime
                .block_on(server.search_symbol(Parameters(search)))
                .expect("search should succeed")
                .0;
            let target = found
                .matches
                .iter()
                .find(|row| {
                    row.symbol == name && (name != "tip" || row.path.ends_with("/tip.blade.php"))
                })
                .expect("the outline contains the symbol");
            let params = FindReferencesParams {
                target: target.target_ref.clone(),
                include_definition: Some(false),
                ..Default::default()
            };
            let references = runtime
                .block_on(server.find_references(Parameters(params)))
                .expect("the result should identify the indexed declaration")
                .0;
            assert_eq!(references.matches.len(), 1, "{name}");
            let usage = &references.matches[0];
            assert_eq!((usage.path.as_str(), usage.line), (path, line));
            assert_eq!(usage.precision.as_deref(), Some("precise"));
        }
        let section = runtime
            .block_on(server.search_symbol(Parameters(SearchSymbolParams {
                query: "cart-title".to_owned(),
                ..Default::default()
            })))
            .expect("find section")
            .0
            .matches
            .remove(0);
        assert_eq!(section.column, Some(13));
        for (tool, result) in navigation_answers(server, &json!({"target":section.target_ref})) {
            if matches!(tool, "go_to_definition" | "find_declarations") {
                assert_eq!(result["matches"][0]["column"], 13, "{tool}");
            }
        }
        for (query, count, path) in [
            ("@icon", 1, "app/Views.php"),
            ("icon", 1, "app/Views.php"),
            ("cart.summary", 1, "resources/views/cart/summary.blade.php"),
            ("<x-modal", 1, "app/View/Components/Modal.php"),
            ("</x-modal", 1, "app/View/Components/Modal.php"),
            ("x-modal", 2, "app/View/Components/Modal.php"),
        ] {
            let params = crate::mcp::types::SearchTextParams {
                query: query.to_owned(),
                path_regex: Some("^resources/views/".to_owned()),
                ..Default::default()
            };
            let hits = runtime
                .block_on(server.search_text(Parameters(params)))
                .expect("search directive or component")
                .0
                .matches;
            assert_eq!(hits.len(), count, "{query}");
            for hit in hits {
                let params = GoToDefinitionParams {
                    target: hit.target_ref,
                    ..Default::default()
                };
                let definition = runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("follow the template hit")
                    .0;
                assert_eq!(definition.matches.len(), 1, "{query}");
                assert_eq!(definition.matches[0].path, path);
            }
        }
        let hit = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "scripts".into(),
                    ..Default::default()
                })),
            )
            .expect("stack key")
            .0
            .matches
            .remove(0);
        for params in [
            GoToDefinitionParams {
                target: hit.target_ref,
                ..Default::default()
            },
            GoToDefinitionParams {
                path: Some(hit.path),
                line: Some(hit.line),
                column: Some(hit.column),
                ..Default::default()
            },
        ] {
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("stack key is not a declaration of the enclosing view")
                .0;
            assert!(answer.matches.is_empty());
            assert!(!answer.completeness.complete);
        }
    });
}

#[test]
fn blade_literal_hits_do_not_identify_the_view_or_a_namesake() {
    use crate::mcp::types::{NavigationTargetSelectionStatus, SearchTextParams};

    let view = "resources/views/products/view.blade.php";
    let component = "shop/views/components/breadcrumbs/index.blade.php";
    let files = [
        ("composer.json", "{}"),
        ("app/Nav.php", "<?php function breadcrumbs() {}"),
        (
            "shop/Provider.php",
            "<?php class Provider { function boot() { $this->loadViewsFrom(__DIR__.'/views', 'shop'); } }",
        ),
        (component, "<nav />"),
        (
            view,
            r#"    @if ((core()->getConfigData('general.general.breadcrumbs.shop')))
            <x-shop::breadcrumbs />
    @endif
    {{ $settings["breadcrumbs"] }}
    @foreach ($items as $item)
        @lang($item['breadcrumbs'])
    @endforeach"#,
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let hits = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: "breadcrumbs".into(),
                path_regex: Some("products/view[.]blade[.]php$".into()),
                ..Default::default()
            })))
            .expect("search the product view")
            .0
            .matches;
        assert_eq!(hits.len(), 4);
        let definition = |params| {
            runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("resolve the selected occurrence")
                .0
        };
        let binding = definition(GoToDefinitionParams {
            path: Some(view.into()),
            line: Some(6),
            column: Some(16),
            ..Default::default()
        });
        assert_eq!(binding.matches.len(), 1);
        assert_eq!(binding.matches[0].line, 5);
        for hit in hits {
            let follow = GoToDefinitionParams {
                target: Some(hit.target_ref.expect("issued text target")),
                ..Default::default()
            };
            let cursor = GoToDefinitionParams {
                symbol: Some("breadcrumbs".into()),
                path: Some(hit.path),
                line: Some(hit.line),
                column: Some(hit.column),
                ..Default::default()
            };
            for params in [follow, cursor] {
                let answer = definition(params);
                if hit.line == 2 {
                    assert_eq!(answer.mode, NavigationMode::Precise);
                    assert_eq!(answer.matches.len(), 1);
                    let tag = &answer.matches[0];
                    assert_eq!((tag.path.as_str(), tag.line, tag.column), (component, 1, 1));
                } else {
                    assert!(answer.matches.is_empty());
                    assert!(!answer.completeness.complete);
                    let selection = answer.target_selection.expect("unresolved literal");
                    assert_eq!(
                        selection.status,
                        NavigationTargetSelectionStatus::Unresolved
                    );
                    assert_eq!(selection.symbol_query, "breadcrumbs");
                    assert!(selection.selected_stable_symbol_id.is_none());
                }
            }
        }
        let module = definition(GoToDefinitionParams {
            symbol: Some("products.view".into()),
            ..Default::default()
        });
        assert_eq!(module.mode, NavigationMode::Precise);
        assert_eq!(module.matches.len(), 1);
        let file = &module.matches[0];
        assert_eq!((file.path.as_str(), file.line, file.column), (view, 1, 1));
    });
}

#[test]
fn php_uses_without_a_type_count_as_guesses_if_they_are_written_like_the_symbol() {
    let workspace_root = temp_workspace_root("own-php-index-guesses");
    let bin_dir = temp_workspace_root("own-php-index-guesses-bin");
    fs::create_dir_all(&bin_dir).expect("failed to create fake bin dir");
    for (path, contents) in [
        (
            "Order.php",
            "<?php\nclass Order {\n    public $total;\n    function ship() {}\n    \
             function total() {}\n    function format() {}\n}\n",
        ),
        (
            "run.php",
            "<?php\nfunction run(Order $order, $größe) {\n    $order->ship();\n    \
             $größe->ship(); $größe->ship;\n    $größe->total;\n    $größe->total();\n    \
             $größe->format();\n}\n",
        ),
    ] {
        fs::write(workspace_root.join(path), contents).expect("failed to write fixture");
    }
    with_fake_precise_generator_path(&bin_dir, || {
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        generate_for_command_line(&server, &workspace.repository_id, &[]);

        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let references = |line: usize, column: usize| {
            let params = FindReferencesParams {
                path: Some("Order.php".to_owned()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            };
            let response = runtime.block_on(server.find_references(Parameters(params)));
            let places = response.expect("there should be an answer").0.matches;
            let places = places.into_iter().map(|found| {
                let precision = found.precision.unwrap_or_default();
                format!("{}:{}:{} {precision}", found.path, found.line, found.column)
            });
            places.collect::<Vec<_>>()
        };
        assert_eq!(
            references(4, 14),
            [
                "Order.php:4:14 precise",
                "run.php:3:13 precise",
                "run.php:4:15 heuristic"
            ]
        );
        // `total` is ambiguous between a property and a method.
        assert_eq!(references(5, 14), ["Order.php:5:14 precise"]);
        // `format` could also be a date method.
        assert_eq!(references(6, 14), ["Order.php:6:14 precise"]);
    });
    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_dir_all(bin_dir);
}

#[test]
fn an_open_union_arm_does_not_repeat_a_known_trait_call() {
    let source = "<?php
trait Shipping { function shipOrder() {} }
class Order { use Shipping; }
class Pending extends Missing {}
function run(Order|Pending $order, $other) {
    $order->shipOrder(); $order->shipOrder(); $other->shipOrder();
}
";
    with_indexed_files(&[("ship.php", source)], |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
        let search = SearchSymbolParams {
            query: "shipOrder".to_owned(),
            ..Default::default()
        };
        let found = runtime.block_on(server.search_symbol(Parameters(search)));
        let found = found.expect("find the trait method").0;
        let target = found.matches[0].target_ref.clone();
        let references = FindReferencesParams {
            target: target.clone(),
            include_definition: Some(false),
            response_mode: Some(ResponseMode::Full),
            ..Default::default()
        };
        let refs = runtime.block_on(server.find_references(Parameters(references)));
        let refs = refs.expect("find uses of the trait method").0;
        assert_eq!(refs.mode, NavigationMode::PrecisePartial);
        let metadata = refs.metadata.expect("coverage");
        assert_eq!(metadata["open_places_with_this_name"], 3);
        assert!(refs.recovery.next_actions.iter().any(|action| {
            matches!(&action.target, crate::mcp::types::NextActionTarget::SearchText(params) if params.query == "shipOrder")
                && action.reason.contains('3')
        }));
        let expected = [
            (Some(13), Some("precise")),
            (Some(34), Some("precise")),
            (Some(55), Some("heuristic")),
        ];
        assert_eq!(refs.total_matches, expected.len());
        let sites = refs.matches.iter();
        let sites = sites.map(|row| (Some(row.column), row.precision.as_deref()));
        assert_eq!(sites.collect::<Vec<_>>(), expected);

        let mut params = IncomingCallsParams {
            target,
            limit: Some(2),
            ..Default::default()
        };
        for page in expected.chunks(2) {
            let calls = runtime.block_on(server.incoming_calls(Parameters(params.clone())));
            let calls = calls.expect("page through trait calls").0;
            assert_eq!(calls.mode, NavigationMode::PrecisePartial);
            assert_eq!(calls.completeness.total, Some(expected.len()));
            let sites = calls.matches.iter();
            let sites = sites.map(|row| (row.call_column, row.precision.as_deref()));
            assert_eq!(sites.collect::<Vec<_>>(), page);
            params.continuation = calls.completeness.continuation;
        }
        assert!(params.continuation.is_none());
    });
}
