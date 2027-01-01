//! Recovery for generated JVM names. Gradle catalogs, Android resources, and protobuf
//! schemas can guide a follow-up search without defining the Kotlin symbol itself.

use super::*;

#[test]
fn gradle_catalog_accessors_offer_local_keys_without_claiming_definitions() {
    use crate::mcp::types::{SearchPatternType, SearchTextParams};

    let app = "app/build.gradle.kts";
    let feature = "feature/settings/impl/build.gradle.kts";
    let kotlin = "feature/settings/impl/src/main/kotlin/SettingsDialog.kt";
    let catalog = "gradle/libs.versions.toml";
    let toml = r#"[libraries]
google-oss-licenses = "com.google.android.gms:play-services-oss-licenses:1"
# other-oss-licenses = "test:missing:1"
[plugins]
google-osslicenses = { id = "com.google.android.gms.oss-licenses-plugin", version = "1" }
"#;
    let files = [
        (catalog, toml),
        ("other/gradle/libs.versions.toml", toml),
        (
            app,
            "plugins {
    alias(libs.plugins.google.osslicenses)
    alias(libs.plugins.google.oss.licenses)
}",
        ),
        (
            feature,
            "dependencies {
    implementation(libs.google.oss.licenses); implementation(libs.other.oss.licenses)
    implementation(vendor.libs.google.oss.licenses)
}",
        ),
        (
            kotlin,
            "import com.google.android.gms.oss.licenses.OssLicensesMenuActivity
fun show() = OssLicensesMenuActivity::class.java
fun unrelated() = libs.google.oss.licenses",
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let repository_id = server.known_workspaces().remove(0).repository_id;
        let sources = BTreeMap::from(files);
        let hits = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: "OssLicensesMenuActivity|osslicenses|licenses".into(),
                pattern_type: Some(SearchPatternType::Regex),
                ..Default::default()
            })))
            .expect("find uses")
            .0;
        for (path, line, spelling, expected) in [
            (app, 2, "osslicenses", Some(("google-osslicenses", 5))),
            (
                feature,
                2,
                "google.oss.licenses",
                Some(("google-oss-licenses", 2)),
            ),
            (app, 3, "licenses", None), // Wrong catalog section.
            (feature, 2, "other.oss.licenses", None), // Comment only, next to a real alias.
            (feature, 3, "licenses", None), // Not the libs receiver.
            (kotlin, 1, "OssLicensesMenuActivity", None),
            (kotlin, 2, "OssLicensesMenuActivity", None),
            (kotlin, 3, "licenses", None),
        ] {
            let name = spelling.rsplit('.').next().expect("leaf name");
            let column = column_of(sources[path], line, spelling) + spelling.len() - name.len();
            let hit = hits
                .matches
                .iter()
                .find(|hit| hit.path == path && hit.line == line && hit.column == column)
                .expect("search hit at the selected name");
            for input in [
                json!({"path": path, "line": line, "column": column + 1}),
                json!({"target": hit.target_ref}),
            ] {
                let definition = serde_json::from_value(input.clone()).expect("definition params");
                let declaration = serde_json::from_value(input).expect("declaration params");
                let def = runtime
                    .block_on(server.go_to_definition(Parameters(definition)))
                    .expect("definition");
                let decl = runtime
                    .block_on(server.find_declarations(Parameters(declaration)))
                    .expect("declaration");
                for answer in [json!(def.0), json!(decl.0)] {
                    let Some((key, row)) = expected else {
                        assert_eq!(
                            answer["error_code"], "OUTSIDE_REPOSITORY",
                            "{path}:{line}:{column}"
                        );
                        assert_eq!(answer["completeness"]["complete"], true);
                        continue;
                    };
                    assert_eq!(answer["matches"], json!([]));
                    assert_eq!(answer["target_selection"]["status"], "unresolved");
                    assert_eq!(answer["target_selection"]["symbol_query"], name);
                    assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
                    assert_eq!(answer["completeness"]["complete"], false);
                    let action = &answer["next_actions"][0];
                    assert_eq!(action["tool"], "search_text");
                    let params: SearchTextParams =
                        serde_json::from_value(action["arguments"].clone())
                            .expect("catalog search");
                    assert_eq!(params.query, key);
                    assert_ne!(params.pattern_type, Some(SearchPatternType::Regex));
                    assert_eq!(params.repository_id.as_ref(), Some(&repository_id));
                    let found = runtime
                        .block_on(server.search_text(Parameters(params)))
                        .expect("replay catalog search")
                        .0;
                    assert_eq!(found.matches.len(), 1);
                    assert_eq!(
                        (found.matches[0].path.as_str(), found.matches[0].line),
                        (catalog, row)
                    );
                }
            }
        }
    });
}

#[test]
fn kotlin_build_config_fields_offer_only_the_owning_modules_script() {
    use crate::mcp::types::{SearchPatternType, SearchTextParams};

    let path = "tools/benchmarks/src/main/kotlin/Utils.kt";
    let script = "tools/benchmarks/build.gradle.kts";
    let source = "package sample
import sample.benchmarks.BuildConfig
import java.io.ByteArrayOutputStream
val PACKAGE_NAME = buildString {
    append(BuildConfig.APP_FLAVOR_SUFFIX)
}
fun other() = BuildConfig.OTHER_MODULE
fun old() = BuildConfig.REMOVED
fun value() = BuildConfig.VALUE_ONLY";
    let foreign = "tools/benchmarks/src/main/kotlin/Foreign.kt";
    let files = [
        (path, source),
        (
            foreign,
            "import sample.app.BuildConfig\nfun foreign() = BuildConfig.APP_FLAVOR_SUFFIX",
        ),
        (
            script,
            r#"android {
    namespace = "sample.benchmarks"
    defaultConfig {
        buildConfigField(
            "String",
            "APP_FLAVOR_SUFFIX",
            "VALUE_ONLY"
        )
        /* buildConfigField("String", "REMOVED", "") */
    }
}"#,
        ),
        (
            "app/build.gradle.kts",
            r#"android {
    namespace = "sample.app"
    buildConfigField("String", "APP_FLAVOR_SUFFIX", "")
}"#,
        ),
        (
            "tools/build.gradle.kts",
            r#"android {
    namespace = "sample.benchmarks"
    buildConfigField("String", "OTHER_MODULE", "")
}"#,
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let repository_id = server.known_workspaces().remove(0).repository_id;
        let field = "APP_FLAVOR_SUFFIX";
        let hits = runtime
            .block_on(server.search_text(Parameters(SearchTextParams {
                query: field.into(),
                ..Default::default()
            })))
            .expect("find generated field")
            .0;
        let hit = hits
            .matches
            .iter()
            .find(|hit| hit.path == path)
            .expect("use");
        for input in [
            json!({"path": path, "line": 5, "column": column_of(source, 5, field) + 1}),
            json!({"target": hit.target_ref}),
        ] {
            let definition = serde_json::from_value(input.clone()).expect("definition params");
            let declaration = serde_json::from_value(input).expect("declaration params");
            let def = runtime
                .block_on(server.go_to_definition(Parameters(definition)))
                .expect("definition");
            let decl = runtime
                .block_on(server.find_declarations(Parameters(declaration)))
                .expect("declaration");
            for answer in [json!(def.0), json!(decl.0)] {
                assert_eq!(answer["matches"], json!([]));
                assert_eq!(answer["target_selection"]["status"], "unresolved");
                assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
                assert_eq!(answer["completeness"]["complete"], false);
                let action = &answer["next_actions"][0];
                assert_eq!(action["tool"], "search_text");
                let params: SearchTextParams =
                    serde_json::from_value(action["arguments"].clone()).expect("field search");
                assert_eq!(params.repository_id.as_ref(), Some(&repository_id));
                assert_eq!(params.query, field);
                assert_ne!(params.pattern_type, Some(SearchPatternType::Regex));
                assert_eq!(
                    (params.word, params.case_sensitive),
                    (Some(true), Some(true))
                );
                let found = runtime
                    .block_on(server.search_text(Parameters(params)))
                    .expect("replay field search")
                    .0;
                assert_eq!(found.matches.len(), 1);
                assert_eq!(
                    (found.matches[0].path.as_str(), found.matches[0].line),
                    (script, 6)
                );
            }
        }
        let sources = BTreeMap::from(files);
        let definition = |file: &str, line, name| {
            let params = GoToDefinitionParams {
                path: Some(file.to_owned()),
                line: Some(line),
                column: Some(column_of(sources[file], line, name)),
                ..Default::default()
            };
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("definition");
            json!(answer.0)
        };
        for (file, line, name) in [
            (path, 3, "ByteArrayOutputStream"),
            (path, 7, "OTHER_MODULE"),
            (path, 8, "REMOVED"),
            (path, 9, "VALUE_ONLY"),
            (foreign, 2, field),
        ] {
            let outside = definition(file, line, name);
            assert_eq!(outside["error_code"], "OUTSIDE_REPOSITORY", "{file}:{line}");
            assert_eq!(outside["completeness"]["complete"], true);
        }
        let local = definition(path, 4, "PACKAGE_NAME");
        assert_eq!(local["mode"], "precise");
        assert_eq!(local["matches"][0]["path"], path);
        assert_eq!(local["matches"][0]["line"], 4);
    });
}

#[test]
fn kotlin_generated_imports_offer_input_searches_only_for_project_packages() {
    let path = "app/src/main/kotlin/Screen.kt";
    let source = "package ui
import sample.options.keys.GeneratedOption
import vendor.model.GeneratedItem
fun current() = GeneratedOption.USE_GRID
fun other() = GeneratedItem.USE_GRID";
    let plugin = "buildSrc/Generate.kt";
    let catalog = "config/options.json";
    let files = [
        (path, source),
        (
            "options/Option.kt",
            "package sample.options\ninterface Option",
        ),
        (plugin, r#"val className = "GeneratedOption""#),
        (catalog, r#"[{"key":"use_grid"}]"#),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        for (line, name, expected) in [
            (2, "GeneratedOption", Some(plugin)),
            (3, "GeneratedItem", None),
            (4, "GeneratedOption", Some(plugin)),
            (4, "USE_GRID", Some(catalog)),
            (5, "GeneratedItem", None),
            (5, "USE_GRID", None),
        ] {
            let input = json!({"path":path, "line":line, "column":column_of(source, line, name)});
            for (_, answer) in navigation_answers(server, &input).into_iter().take(2) {
                let Some(expected) = expected else {
                    assert_eq!(answer["error_code"], "OUTSIDE_REPOSITORY");
                    continue;
                };
                assert_eq!(answer["completeness"]["complete"], false, "{name}");
                assert_eq!(answer["target_selection"]["status"], "unresolved");
                let action = &answer["next_actions"][0];
                assert_eq!(action["tool"], "search_text");
                let params = serde_json::from_value(action["arguments"].clone()).expect("search");
                let hits = runtime
                    .block_on(server.search_text(Parameters(params)))
                    .expect("check possible generator input")
                    .0;
                assert_eq!(hits.matches.len(), 1);
                assert_eq!(hits.matches[0].path, expected);
            }
        }
    });
}

#[test]
fn kotlin_view_binding_offers_only_the_owning_layout_and_direct_view_ids() {
    use crate::mcp::types::SearchTextParams;

    let path = "app/src/main/kotlin/ui/Orders.kt";
    let source = r#"package sample.ui
import sample.databinding.FragmentOrdersBinding
open class Base<T> { var binding: T? = null }
class Orders : Base<FragmentOrdersBinding?>() {
    fun create() = FragmentOrdersBinding.inflate(null)
    fun init() = binding!!.xsbHours.setDefaultValue(1)
    fun read() = binding!!.xsbHours.selectedNumber
    fun check() { binding!!.scbProcessing.isChecked = true }
    fun shadow(binding: String) = binding!!.xsbHours
    fun local() { val binding = ""; binding!!.scbProcessing }
    fun missing() = binding!!.removedView
    // binding!!.xsbHours
    fun text() = "FragmentOrdersBinding.inflate(null)"
    fun checked() = binding!!.scbProcessing.isChecked
}
class Other : Base<String>() { fun read() = binding!!.xsbHours }
"#;
    let layout = "app/src/main/res/layout/fragment_orders.xml";
    let xml = r#"<LinearLayout>
    <View android:id="@+id/xsb_hours" />
    <View android:id="@+id/scb_processing" />
    <View android:id="@+id/selected_number" />
    <!-- <View android:id="@+id/removed_view" /> -->
    <View android:tag="@+id/removed_view" />
</LinearLayout>"#;
    let build = "android { buildFeatures { viewBinding true }\n namespace 'sample' }";
    let files = [
        (path, source),
        ("app/build.gradle", build),
        (layout, xml),
        ("other/build.gradle", build),
        ("other/src/main/res/layout/fragment_orders.xml", xml),
        ("app/src/main/res/layout/another.xml", xml),
        ("missing/build.gradle", build),
        ("disabled/src/main/res/layout/fragment_orders.xml", xml),
        (
            "disabled/build.gradle.kts",
            r#"android { namespace = "sample"; buildFeatures { /* viewBinding = true */ viewBinding = false } }"#,
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let workspace = server.known_workspaces().remove(0);
        let definition = |line, name| {
            let params = GoToDefinitionParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column_of(source, line, name) + 1),
                ..Default::default()
            };
            json!(
                runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("definition")
                    .0
            )
        };
        for (line, name, id) in [
            (5, "FragmentOrdersBinding", None),
            (6, "xsbHours", Some("xsb_hours")),
            (7, "xsbHours", Some("xsb_hours")),
            (8, "scbProcessing", Some("scb_processing")),
            (14, "scbProcessing", Some("scb_processing")),
        ] {
            let answer = definition(line, name);
            assert_eq!(answer["matches"], json!([]));
            assert_eq!(answer["target_selection"]["status"], "unresolved");
            assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
            assert_eq!(answer["completeness"]["complete"], false);
            let action = &answer["next_actions"][0];
            let args = &action["arguments"];
            assert_eq!(args["repository_id"], workspace.repository_id);
            if let Some(id) = id {
                assert_eq!(action["tool"], "search_text");
                let params: SearchTextParams =
                    serde_json::from_value(args.clone()).expect("search");
                assert_eq!(params.query, id);
                let hits = runtime
                    .block_on(server.search_text(Parameters(params)))
                    .expect("ID search")
                    .0;
                assert_eq!(hits.matches.len(), 1);
                assert_eq!(hits.matches[0].path, layout);
            } else {
                assert_eq!(action["tool"], "list_files");
                let params = serde_json::from_value(args.clone()).expect("list");
                let list = runtime
                    .block_on(server.list_files(Parameters(params)))
                    .expect("layout")
                    .0;
                assert_eq!(list.files.len(), 1);
                assert_eq!(list.files[0].path, layout);
            }
        }
        assert_eq!(
            definition(7, "selectedNumber")["error_code"],
            "OUTSIDE_REPOSITORY"
        );
        for (file, text) in [
            (path, source.replace("import sample.", "import vendor.")),
            (path, source.replace("import sample.", "// import sample.")),
            ("missing/src/main/kotlin/Orders.kt", source.to_owned()),
            ("disabled/src/main/kotlin/Orders.kt", source.to_owned()),
        ] {
            let cursor = (6, column_of(&text, 6, "xsbHours"));
            assert!(
                FriggMcpServer::gradle_accessor_source(
                    &workspace.root,
                    file,
                    &text,
                    cursor,
                    "xsbHours",
                    None,
                )
                .is_none(),
                "{file}"
            );
        }
        for (line, name) in [
            (9, "xsbHours"),
            (10, "scbProcessing"),
            (11, "removedView"),
            (12, "xsbHours"),
            (13, "FragmentOrdersBinding"),
            (16, "xsbHours"),
        ] {
            let cursor = (line, column_of(source, line, name));
            assert!(
                FriggMcpServer::gradle_accessor_source(
                    &workspace.root,
                    path,
                    source,
                    cursor,
                    name,
                    None
                )
                .is_none(),
                "line {line}"
            );
        }
    });
}

#[test]
fn kotlin_view_binding_follows_the_indexed_holder_field_for_cursors_and_search_hits() {
    use crate::mcp::types::SearchTextParams;

    let path = "app/src/main/kotlin/ui/TaskPagingAdapter.kt";
    let class = "AdapterTasksCardViewListItemBinding";
    let source = r#"package sample.ui
import sample.databinding.AdapterTasksCardViewListItemBinding
class TaskPagingAdapter {
    fun create() = AdapterTasksCardViewListItemBinding.inflate(null)
    fun bind(holder: MyViewHolder) {
        holder.binding.sbEnable.isChecked = true
        holder.binding.sbEnable.setOnClickListener { }
        /*holder.binding.sbEnable.setOnClickListener { }*/
    }
    class MyViewHolder(val binding: AdapterTasksCardViewListItemBinding)
    class Other(val binding: String)
    fun wrong(holder: Other) = holder.binding.sbEnable
    fun missing(holder: MyViewHolder) = holder.binding.removedView
    class BodyHolder(value: AdapterTasksCardViewListItemBinding) { val binding: AdapterTasksCardViewListItemBinding = value }
    fun read(holder: BodyHolder, binding: String) = holder.binding.sbEnable
}
"#;
    let layout = "app/src/main/res/layout/adapter_tasks_card_view_list_item.xml";
    let xml = "<LinearLayout>\n<View android:id=\"@+id/sb_enable\" />\n</LinearLayout>";
    let build = "android { namespace 'sample'; buildFeatures { viewBinding true } }";
    let alias = "app/src/main/kotlin/ui/Aliased.kt";
    let aliased = r#"package sample.ui
import sample.databinding.AdapterTasksCardViewListItemBinding as RowBinding
class Aliased(val binding: RowBinding)
fun readAlias(holder: Aliased) = holder.binding.sbEnable
"#;
    let files = [
        (path, source),
        (alias, aliased),
        ("app/build.gradle", build),
        (layout, xml),
        ("app/src/main/res/layout/row.xml", xml),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let workspace = server.known_workspaces().remove(0);
        let sources = BTreeMap::from(files);
        let cursor = |file: &str, line, name: &str| {
            let column = column_of(sources[file], line, name);
            json!({"path": file, "line": line, "column": column})
        };
        let definition = |input: Value| {
            let params = serde_json::from_value(input).expect("definition params");
            json!(
                runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("definition")
                    .0
            )
        };
        for (name, lines) in [
            (class, [2, 4, 10]),
            ("sbEnable", [6, 7, 15]),
            (".sbEnable", [6, 7, 15]),
        ] {
            let hits = runtime
                .block_on(server.search_text(Parameters(SearchTextParams {
                    query: name.into(),
                    ..Default::default()
                })))
                .expect("find Kotlin uses")
                .0;
            for line in lines {
                let hit = hits
                    .matches
                    .iter()
                    .find(|hit| hit.path == path && hit.line == line)
                    .expect("use");
                let token = name.trim_start_matches('.');
                for input in [cursor(path, line, token), json!({"target": hit.target_ref})] {
                    let params = serde_json::from_value(input.clone()).expect("declaration params");
                    let decl = runtime
                        .block_on(server.find_declarations(Parameters(params)))
                        .expect("declaration");
                    for answer in [definition(input), json!(decl.0)] {
                        assert_eq!(answer["matches"], json!([]));
                        assert_eq!(answer["error_code"], "UNRESOLVED_NAME", "{line}: {answer}");
                        assert_eq!(answer["completeness"]["complete"], false);
                        let action = &answer["next_actions"][0];
                        let args = &action["arguments"];
                        assert_eq!(args["repository_id"], workspace.repository_id);
                        assert_eq!(args["path_regex"], format!("^{}$", regex::escape(layout)));
                        if name == class {
                            assert_eq!(action["tool"], "list_files");
                        } else {
                            assert_eq!(action["tool"], "search_text");
                            assert_eq!(args["query"], "sb_enable");
                        }
                    }
                }
            }
        }
        let field = definition(cursor(path, 7, "binding"));
        assert_eq!(field["mode"], "precise");
        assert_eq!(field["matches"][0]["line"], 10);
        let comment = definition(cursor(path, 8, "sbEnable"));
        assert!(!comment.to_string().contains("Android View Binding"));
        for (file, line, name) in [
            (path, 7, "setOnClickListener"),
            (path, 12, "sbEnable"),
            (path, 13, "removedView"),
            (alias, 2, class),
            (alias, 3, "RowBinding"),
            (alias, 4, "sbEnable"),
        ] {
            let answer = definition(cursor(file, line, name));
            assert_eq!(
                answer["error_code"], "OUTSIDE_REPOSITORY",
                "{file}:{line}: {answer}"
            );
        }
    });
}

#[test]
fn kotlin_compose_strings_offer_localized_values_in_the_imported_module() {
    let local = "app/src/commonMain/kotlin/Theme.kt";
    let foreign = "app/src/commonMain/kotlin/Foreign.kt";
    let source = "import sample.resources.*\nfun label() = Res.string.theme_auto\nfun text() = Res.string.theme_auto.getSync()";
    let other = "import sample.resources.*\nimport vendor.Res\nfun label() = Res.string.theme_auto";
    let xml = r#"<resources><string name="theme_auto">Auto</string></resources>"#;
    let default = "app/src/commonMain/composeResources/values/labels.xml";
    let localized = "app/src/commonMain/composeResources/values-de/labels.xml";
    let files = [
        (local, source),
        (foreign, other),
        (
            "app/build.gradle.kts",
            r#"compose.resources { packageOfResClass = "sample.resources" }"#,
        ),
        (default, xml),
        (localized, xml),
        (
            "other/src/commonMain/composeResources/values/labels.xml",
            xml,
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = |path: &str, text, line| {
            let params = GoToDefinitionParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column_of(text, line, "theme_auto")),
                ..Default::default()
            };
            json!(
                runtime
                    .block_on(server.go_to_definition(Parameters(params)))
                    .expect("definition")
                    .0
            )
        };
        let answer = definition(local, source, 2);
        assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
        assert_eq!(answer["completeness"]["complete"], false);
        let action = &answer["next_actions"][0];
        assert_eq!(action["tool"], "search_text");
        let chained = definition(local, source, 3);
        assert_eq!(chained["error_code"], "UNRESOLVED_NAME");
        assert_eq!(
            &chained["next_actions"][0]["arguments"],
            &action["arguments"]
        );
        let params = serde_json::from_value(action["arguments"].clone()).expect("XML search");
        let hits = runtime
            .block_on(server.search_text(Parameters(params)))
            .expect("search")
            .0;
        let mut paths: Vec<_> = hits.matches.iter().map(|hit| hit.path.as_str()).collect();
        paths.sort_unstable();
        assert_eq!(paths, [localized, default]);
        assert_eq!(
            definition(foreign, other, 3)["error_code"],
            "OUTSIDE_REPOSITORY"
        );
    });
}

#[test]
fn kotlin_generated_proto_types_offer_a_literal_search_instead_of_an_outside_verdict() {
    use crate::mcp::types::{SearchPatternType, SearchTextParams};

    let path = "app/src/main/kotlin/Preferences.kt";
    let source = "package app.store
import androidx.datastore.core.DataStore
import app.model.Theme
fun read(value: ThemeProto) = when (value) {
    ThemeProto.THEME_DARK -> Theme.DARK
}
fun write(value: Theme) = when (value) {
    Theme.DARK -> ThemeProto.THEME_DARK
}
fun other() = ForeignProto.THEME_DARK
fun decoy() = ThemeProto.THEME_LIGHT
fun comment() = ThemeProto.THEME_OLD
fun readStore(data: DataStore<Preferences>) = data
fun unrelated(nested: Nested) = nested
fun PreferencesKt.Dsl.clear() {
    followedIds.clear()
}
fun reset(data: Preferences) = data.copy {
    followedIds.clear()
}
fun readMaps(data: List<Preferences>) = data.map {
    it.followedTopicIdsMap.keys
    it.viewedNewsResourceIdsMap.keys
}
fun migrated(after: Preferences) = after.followedTopicIdsMap
fun scalar(p: Preferences) = p.topicCountMap
fun removed(p: Preferences) = p.removedIdsMap
fun foreign(p: Preferences) = p.foreignIdsMap
fun missing(p: Preferences) = p.unrelatedMap
fun method(p: Preferences) = p.followedTopicIdsMap()
class Local(val followedIdsMap: Int)
fun local(value: Local) = value.followedIdsMap
";
    let schema = "wire/src/main/proto/data/theme.proto";
    let files = [
        (path, source),
        ("Theme.kt", "package app.model\nenum class Theme { DARK }"),
        (
            schema,
            r#"syntax = "proto3";
option java_package = "app.store";
option java_multiple_files = true;
enum ThemeProto {
  THEME_DARK = 0; /* THEME_OLD = 1; */
}
enum AnotherProto { THEME_LIGHT = 0; }
message Preferences {
  message Nested {}
  map<string, bool> followed_ids = 1;
  map<string, bool> followed_topic_ids = 2;
  map<string, bool> viewed_news_resource_ids = 3;
  int32 topic_count = 4;
  // map<string, bool> removed_ids = 5;
}
"#,
        ),
        (
            "other.proto",
            r#"package app.store; option java_package = "app.other";
option java_multiple_files = true; enum ForeignProto { THEME_DARK = 0; }
message Foreign { map<string, bool> foreign_ids = 1; }"#,
        ),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let definition = |line, name| {
            let params = GoToDefinitionParams {
                path: Some(path.to_owned()),
                line: Some(line),
                column: Some(column_of(source, line, name)),
                ..Default::default()
            };
            let answer = runtime
                .block_on(server.go_to_definition(Parameters(params)))
                .expect("definition");
            json!(answer.0)
        };
        for (line, name, row) in [
            (5, "ThemeProto", 4),
            (5, "THEME_DARK", 5),
            (8, "THEME_DARK", 5),
            (13, "Preferences", 8),
        ] {
            let answer = definition(line, name);
            assert_eq!(answer["matches"], json!([]));
            assert_eq!(answer["target_selection"]["status"], "unresolved");
            assert_eq!(answer["error_code"], "UNRESOLVED_NAME");
            assert_eq!(answer["completeness"]["complete"], false);
            let action = &answer["next_actions"][0];
            assert_eq!(action["tool"], "search_text");
            let params: SearchTextParams =
                serde_json::from_value(action["arguments"].clone()).expect("replayable search");
            assert_eq!(params.query, name);
            assert_ne!(params.pattern_type, Some(SearchPatternType::Regex));
            let hits = runtime
                .block_on(server.search_text(Parameters(params)))
                .expect("literal search")
                .0;
            assert!(
                hits.matches
                    .iter()
                    .any(|hit| hit.path == schema && hit.line == row)
            );
        }
        for (line, name, spelling, row) in [
            (15, "PreferencesKt", "Preferences", 8),
            (15, "Dsl", "Preferences", 8),
            (16, "followedIds", "followed_ids", 10),
            (19, "followedIds", "followed_ids", 10),
            (22, "followedTopicIdsMap", "followed_topic_ids", 11),
            (
                23,
                "viewedNewsResourceIdsMap",
                "viewed_news_resource_ids",
                12,
            ),
            (25, "followedTopicIdsMap", "followed_topic_ids", 11),
        ] {
            let answer = definition(line, name);
            assert_eq!(answer["matches"], json!([]));
            assert_eq!(answer["target_selection"]["status"], "unresolved");
            assert_eq!(
                answer["error_code"], "UNRESOLVED_NAME",
                "{name} at {line}: {answer}"
            );
            assert_eq!(answer["completeness"]["complete"], false);
            assert_eq!(answer["next_actions"][0]["arguments"]["query"], name);
            let params: SearchTextParams =
                serde_json::from_value(answer["next_actions"][1]["arguments"].clone())
                    .expect("schema search");
            assert_eq!(params.query, spelling);
            assert_eq!(params.glob.as_deref(), Some("*.proto"));
            assert_ne!(params.pattern_type, Some(SearchPatternType::Regex));
            assert_eq!(
                (params.word, params.case_sensitive),
                (Some(true), Some(true))
            );
            let hits = runtime
                .block_on(server.search_text(Parameters(params)))
                .expect("replay schema search")
                .0;
            assert_eq!(hits.matches.len(), 1);
            assert_eq!(hits.matches[0].path, schema);
            assert_eq!(hits.matches[0].line, row);
        }
        let domain = definition(8, "DARK");
        assert_eq!(domain["mode"], "precise");
        assert_eq!(domain["matches"][0]["path"], "Theme.kt");
        assert_eq!(domain["matches"][0]["symbol"], "DARK");
        let local = definition(32, "followedIdsMap");
        assert_eq!(local["mode"], "precise");
        assert_eq!(local["matches"][0]["line"], 31);
        for (line, name) in [
            (2, "DataStore"),
            (10, "ForeignProto"),
            (10, "THEME_DARK"),
            (11, "THEME_LIGHT"),
            (12, "THEME_OLD"),
            (14, "Nested"),
            (26, "topicCountMap"),
            (27, "removedIdsMap"),
            (28, "foreignIdsMap"),
            (29, "unrelatedMap"),
            (30, "followedTopicIdsMap"),
        ] {
            let outside = definition(line, name);
            assert_eq!(outside["error_code"], "OUTSIDE_REPOSITORY", "{name}");
            assert_eq!(outside["completeness"]["complete"], true, "{name}");
        }
    });
}

#[test]
fn kotlin_resource_recovery_lists_files_without_claiming_a_definition() {
    let path = "app/src/main/kotlin/Screen.kt";
    let source = "package app.ui
import app.R
import app.R.drawable
import app.R.layout as screens
fun show() = listOf(R.string.badge, R.drawable.badge)
fun system() = android.R.drawable.badge
fun back() = Icons.Filled.ArrowBack
fun qualified() = app.ui.R.drawable.badge
fun imported() = drawable.badge
fun unrelated() = layout.badge
";
    let icon = "app/src/main/res/drawable/badge.xml";
    let dark = "app/src/main/res/drawable-night/badge.xml";
    let files = [
        (path, source),
        (icon, "<vector />"),
        (dark, "<vector />"),
        ("app/src/main/res/layout/badge.xml", "<View />"),
        ("app/src/main/res/drawable/badge_alt.xml", "<vector />"),
        ("app/src/main/res/drawableExtra/badge.xml", "<vector />"),
    ];
    with_indexed_files(&files, |server| {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let repository_id = server.known_workspaces().remove(0).repository_id;
        let hits = runtime
            .block_on(
                server.search_text(Parameters(crate::mcp::types::SearchTextParams {
                    query: "badge".into(),
                    ..Default::default()
                })),
            )
            .expect("find both resources on one line")
            .0;
        let mut questions = Vec::new();
        for (line, token) in [
            (5, "R.drawable.badge"),
            (5, "R.string.badge"),
            (6, "android.R.drawable.badge"),
            (7, "ArrowBack"),
            (8, "app.ui.R.drawable.badge"),
            (9, "drawable.badge"),
            (10, "layout.badge"),
        ] {
            let column = column_of(source, line, token) + token.len() - 2;
            questions.push((token, json!({"path": path, "line": line, "column": column})));
            if let Some(offset) = token.rfind("badge") {
                let start = column_of(source, line, token) + offset;
                let hit = hits
                    .matches
                    .iter()
                    .find(|m| m.line == line && m.column == start)
                    .expect("resource name at the requested column");
                questions.push((token, json!({"target": hit.target_ref})));
            }
        }
        for (token, cursor) in questions {
            let definition = serde_json::from_value(cursor.clone()).expect("definition params");
            let declaration = serde_json::from_value(cursor).expect("declaration params");
            let def = runtime
                .block_on(server.go_to_definition(Parameters(definition)))
                .expect("definition");
            let decl = runtime
                .block_on(server.find_declarations(Parameters(declaration)))
                .expect("declaration");
            for answer in [json!(def.0), json!(decl.0)] {
                let actions = &answer["next_actions"];
                if !matches!(
                    token,
                    "R.drawable.badge" | "app.ui.R.drawable.badge" | "drawable.badge"
                ) {
                    assert!(
                        actions
                            .as_array()
                            .into_iter()
                            .flatten()
                            .all(|a| a["tool"] != "list_files"),
                        "{token}"
                    );
                    if token == "R.string.badge" {
                        assert_eq!(actions[0]["tool"], "search_text");
                        assert_eq!(actions[0]["arguments"]["query"], "badge");
                    }
                    continue;
                }
                assert_eq!(answer["matches"], json!([]));
                assert_eq!(answer["target_selection"]["status"], "unresolved");
                assert_eq!(answer["completeness"]["complete"], false);
                assert_eq!(actions[0]["tool"], "list_files");
                let params: ListFilesParams =
                    serde_json::from_value(actions[0]["arguments"].clone())
                        .expect("replayable list_files");
                assert_eq!(params.repository_id.as_ref(), Some(&repository_id));
                assert_eq!(params.glob.as_deref(), Some("badge.*"));
                assert_eq!(params.limit, Some(10));
                let listed = runtime
                    .block_on(server.list_files(Parameters(params)))
                    .expect("list resource files")
                    .0;
                let paths = listed
                    .files
                    .iter()
                    .map(|file| file.path.as_str())
                    .collect::<BTreeSet<_>>();
                assert_eq!(paths, BTreeSet::from([icon, dark]));
            }
        }
    });
}
