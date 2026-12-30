//! Blade expression links, component lookup and source-span mapping.

mod support;

use frigg_scip::check;
use frigg_scip_php::Php;
use support::expect;

const USER: &str = r"namespace App\Models;
class User {
    const LIMIT = 1;
    public string $name;
    public ?User $friend;
    /** @var User[] */ public array $all;
    public function run(): static { return $this; }
    public static function make(): static { return new static; }
}";

#[test]
fn the_php_in_templates_is_code() {
    expect(&[
        ("app/Models/User.php", USER),
        ("app/helpers.php", r"function user(): \App\Models\User {}"),
        (
            "resources/views/a.blade.php",
            r#"{{-- @var \App\Models\User $user --}} @props(['user']) {{--= App/Models/User# --}}
@use('App\Models\User', 'Person')                     {{--= App/Models/User# App/Models/User# --}}
@use('App\\Models\\{User}')                           {{--= App/Models/User# --}}
{{ $user->name }} {!! $user->run() !!} <?= $user->name ?> {{--= App/Models/User#$name. App/Models/User#run(). App/Models/User#$name. --}}
<p class="{{ $user->name }}" {{ $user->run() }}>      {{--= App/Models/User#$name. App/Models/User#run(). --}}
<!-- {{ $user->name }} -->                            {{--= App/Models/User#$name. --}}
<script>
if (1 <a) { f("{{ $user->name }}") } @json($user->all) {{--= App/Models/User#$name. App/Models/User#$all. --}}
</script>
@foreach ($user->all as $one)                         {{--= App/Models/User#$all. --}}
  {{ $one->name }}                                    {{--= App/Models/User#$name. --}}
  @continue($one->friend)                             {{--= App/Models/User#$friend. --}}
  @if ($one->friend) {{ $one->friend->name }}         {{--= App/Models/User#$friend. App/Models/User#$friend. App/Models/User#$name. --}}
  @elseif (user()->friend) {{ user()->name }} @endif  {{--= user(). App/Models/User#$friend. user(). App/Models/User#$name. --}}
@endforeach
@forelse ($user->all as $key => $one) {{ $one->name }} {{--= App/Models/User#$all. App/Models/User#$name. --}}
@empty {{ $user->name }} @endforelse                  {{--= App/Models/User#$name. --}}
@switch($user->name)                                  {{--= App/Models/User#$name. --}}
  @case(User::LIMIT) {{ $user->name }} @break         {{--= App/Models/User# App/Models/User#LIMIT. App/Models/User#$name. --}}
  @default {{ user()->run() }}                        {{--= user(). App/Models/User#run(). --}}
@endswitch
@php($two = Person::make()) {{ $two->run()->name }}   {{--= App/Models/User# App/Models/User#make(). App/Models/User#run(). App/Models/User#$name. --}}
@php
  $three = $user->run(); // a comment                 {{--= App/Models/User#run(). --}}
@endphp
{{ $three->name }}                                    {{--= App/Models/User#$name. --}}
@php
  $four = f(<<<END
    it's ( {$user->run()} ENDING                      //= App/Models/User#run().
    END) ? user() : $user->friend;                    //= user(). App/Models/User#$friend.
@endphp
{{ $four->name }}                                     {{--= App/Models/User#$name. --}}
@isset($user->friend) {{ $user->friend->name }} @endisset {{--= App/Models/User#$friend. App/Models/User#$friend. App/Models/User#$name. --}}
@can('see', $user->friend) {{ $user->name }} @elsecan('do', user()) @else {{ $user->run() }} @endcan {{--= App/Models/User#$friend. App/Models/User#$name. user(). App/Models/User#run(). --}}
@icon('star', ['size' => $user->name]) @section('title', $user->name) {{--= App/Models/User#$name. App/Models/User#$name. --}}
@inject('found', 'App\Models\User') {{ $found->name }} {{--= App/Models/User# App/Models/User#$name. --}}
@verbatim {{ $user->name }} @endverbatim @{{ $user->name }} {{--= --}}
@media (max-width: 1px) and name() {{ $user::LIMIT }} {{--= App/Models/User#LIMIT. --}}
"#,
        ),
        (
            "resources/views/b.blade.php",
            r"@php
  use App\Models\User;                                //= App/Models/User#
@endphp
{{ User::LIMIT }}                                     {{--= App/Models/User# App/Models/User#LIMIT. --}}
@section('x') @php use App\Models\User as Two; @endphp {{ Two::LIMIT }} @endsection {{--= App/Models/User# App/Models/User# App/Models/User# App/Models/User#LIMIT. --}}
",
        ),
    ]);
}

#[test]
fn custom_directives_bind_to_their_registration_not_php_names() {
    let provider = "app/Providers/Views.php";
    let view = "resources/views/action.blade.php";
    let registration = r"<?php namespace App\Providers;
use Illuminate\Support\Facades\Blade as Compiler;
class Views { function boot() { Compiler::directive('icon', fn ($value) => $value); } }";
    let usage = "        <span>@icon($active ? 'star' : 'outline')</span>";
    let mut files = [
        (provider, registration),
        (
            "app/helpers.php",
            "<?php function icon() {} OtherBlade::directive('icon', $fn);",
        ),
        ("tests/setup.php", "<?php Blade::directive('icon', $test);"),
        (view, usage),
    ]
    .map(|(path, text)| (path.to_owned(), text.to_owned()))
    .into();
    let run = check::run(&Php, &files, None);
    for (path, text, is_definition) in [(provider, registration, true), (view, usage, false)] {
        let doc = &run.documents[path];
        let occurrence = doc
            .occurrences
            .iter()
            .find(|occ| {
                doc.symbols[occ.symbol as usize] == "frigg php . . `app/Providers/Views.php`/icon!"
            })
            .expect("directive should have a shared symbol");
        assert_eq!(occurrence.is_definition, is_definition);
        let place = occurrence.place;
        let line = text
            .lines()
            .nth(place.start_line as usize)
            .expect("source line");
        assert_eq!(
            &line[place.start_column as usize..place.end_column as usize],
            "icon"
        );
    }

    // A second registration invalidates the unchanged template's formerly unique binding.
    files.insert(
        "app/Other.php".into(),
        "<?php Blade::directive('icon', $other);".into(),
    );
    let changed = check::run(&Php, &files, Some(&run));
    let symbols = &changed.documents[view].symbols;
    assert!(
        symbols
            .iter()
            .any(|symbol| symbol == "frigg open php . icon.")
    );
    assert!(!symbols.iter().any(|symbol| symbol.ends_with("/icon!")));
}

#[test]
fn broken_php_stays_where_it_is() {
    expect(&[
        ("app/Models/User.php", USER),
        (
            "resources/views/a.blade.php",
            r"{{-- @var \App\Models\User $user --}} {{-- @var \App\Models\User $other --}}
{{ f($user->name }}                                   {{--= f? user? name? --}}
{{ 'name }} {{ $other->name }}                        {{--= other? name? --}}
<?php if ($other->name): ?> {{ $other->name }} <?php endif; ?> {{--= other? name? other? name? --}}
@foreach ($user) @endforeach                          {{--= user? --}}
",
        ),
    ]);
}

/// Injected template variables have no local declaration.
#[test]
fn variables_come_from_elsewhere() {
    expect(&[
        ("app/Models/User.php", USER),
        (
            "resources/views/a.blade.php",
            r"@props(['one', 'two' => null, 'max-width' => 1])      {{--= --}}
{{ $one }} {{ $two }} {{ $three }} {{ $four }}        {{--= --}}
@php($three = 1) {{ $three }} @php($user = new \App\Models\User) {{--= App/Models/User# --}}
@foreach ($all as $four) {{ $loop->first }} {{ $four }} @endforeach {{--= --}}
{{ $four }} {{ $slot }} {{ collect($more)->map(fn ($one) => $one . $five) }} {{--= --}}
@once {{ $user->name }} @endonce {{ (function () { return $six; })() }} {{--= App/Models/User#$name. --}}
",
        ),
    ]);
}

#[test]
fn blade_loop_targets_rebind_for_navigation_only_inside_the_body() {
    let view = "resources/views/options.blade.php";
    let blade = r#"@php($index = 0)
@foreach ($options as $option)
  <option value="{{ $option->value }}"></option>
@endforeach
@foreach ($options as $option)
  {{ $option }}
@endforeach
@foreach ($options as $index => $option)
  {{ $index }} {{ $option }}
  @forelse ($option->children as $index => $option)
    {{ $index }} {{ $option }}
  @empty
    {{ $index }} {{ $option }}
  @endforelse
  @php($seen = $option)
@endforeach
{{ $index }} {{ $option }} {{ $seen }}
@foreach ($pairs as [$index, &$option])
  {{ $index }} {{ $option }}
@endforeach
@php
  foreach ($options as $option) { echo $option; }
@endphp"#;
    let php = "<?php
foreach ($options as $option) { echo $option; }
foreach ($options as $option) { echo $option; }";
    let files = check::Texts::from([
        (view.into(), blade.into()),
        ("options.php".into(), php.into()),
    ]);
    let run = check::run(&Php, &files, None);
    assert_eq!(run.summary.unfinished, 0);

    // Compare one-based use and definition lines in the original file, not generated PHP.
    let links = |path: &str, variable: &str| {
        let doc = &run.documents[path];
        let lines = files[path].lines().collect::<Vec<_>>();
        let spelling = |p: frigg_scip::Place| {
            &lines[p.start_line as usize][p.start_column as usize..p.end_column as usize]
        };
        let uses = doc
            .occurrences
            .iter()
            .filter(|o| !o.is_definition && spelling(o.place) == variable);
        uses.map(|o| {
            assert!(doc.symbols[o.symbol as usize].starts_with("local "));
            let target = doc
                .occurrences
                .iter()
                .find(|d| d.is_definition && d.symbol == o.symbol)
                .expect("loop variable definition");
            assert_eq!(spelling(target.place), variable);
            (o.place.start_line + 1, target.place.start_line + 1)
        })
        .collect::<Vec<_>>()
    };
    assert_eq!(
        links(view, "$option"),
        [
            (3, 2),
            (6, 5),
            (9, 8),
            (10, 8),
            (11, 10),
            (13, 8),
            (15, 8),
            (17, 2),
            (19, 18),
            (22, 2),
            (22, 2),
        ]
    );
    assert_eq!(
        links(view, "$index"),
        [(9, 8), (11, 10), (13, 8), (17, 1), (19, 18)]
    );
    assert_eq!(links(view, "$seen"), [(17, 15)]);
    assert_eq!(links("options.php", "$option"), [(2, 2), (3, 2), (3, 2)]);
}

#[test]
fn templates_have_names() {
    let shop = "packages/shop/resources/views";
    expect(&[
        ("composer.json", ""),
        ("resources/views/layouts/app.blade.php", ""),
        ("resources/views/part.blade.php", ""),
        ("resources/views/plain.php", "$x; //= x?"),
        ("resources/views/errors/404.blade.php", ""),
        ("resources/views/vendor/shop/cart.blade.php", ""),
        ("themes/dark/part.blade.php", ""),
        ("themes/dark/dark.blade.php", ""),
        ("resources/views/double.php", ""),
        ("themes/dark/double.blade.php", ""),
        ("themes/dark/twice.blade.php", ""),
        ("themes/dark/twice.php", ""),
        ("other/composer.json", ""),
        ("other/resources/views/alone.php", ""),
        (
            "tests/a.php",
            "View::addLocation(__DIR__.'/views'); view('part'); view('own'); //= part? `tests/views/own.blade.php`/",
        ),
        ("tests/views/part.blade.php", ""),
        ("tests/views/own.blade.php", ""),
        ("tests/other/own.blade.php", ""),
        (
            "tests/b.php",
            "View::addLocation(__DIR__.'/other'); view('own'); //= `tests/other/own.blade.php`/",
        ),
        ("packages/shop/composer.json", ""),
        (&format!("{shop}/cart.blade.php"), ""),
        (&format!("{shop}/part.blade.php"), ""),
        (
            &format!("{shop}/item.blade.php"),
            "@include('shop::item') @include('part') {{--= `packages/shop/resources/views/item.blade.php`/ part? --}}",
        ),
        (
            "packages/shop/src/Provider.php",
            r"class Provider { function boot() {
$this->loadViewsFrom(__DIR__.'/../resources/views', 'shop');
$this->loadViewsFrom($this->path, 'other'); } }",
        ),
        (
            "config/view.php",
            "return ['paths' => [resource_path('views'), base_path('themes/light')]];",
        ),
        ("themes/light/light.blade.php", ""),
        (
            "app/Themes.php",
            r"View::addLocation(base_path('themes/dark'));
View::addNamespace('up', [dirname(dirname(__FILE__)).'/themes'.'/light', $path]);
View::addNamespace('two', realpath(((dirname(__DIR__.'/a/b', 3))) . '/themes/light'));
View::addNamespace('join', join_paths(base_path(), 'themes', '..', 'themes', 'light', '.', '.', '.', '.', '.'));
View::addNamespace('no', dirname(__DIR__, 2).'/light'); View::addNamespace('no', __DIR__.'../themes/light');
view('up::light'); view('two::light'); view('join::light'); view('no::light'); //= `themes/light/light.blade.php`/ `themes/light/light.blade.php`/ `themes/light/light.blade.php`/ `no::light`?",
        ),
        (
            "resources/views/a.blade.php",
            r"@extends('layouts.app') @extends('layouts/app')       {{--= `resources/views/layouts/app.blade.php`/ `resources/views/layouts/app.blade.php`/ --}}
@include('plain', ['x' => 1]) @includeIf('missing')   {{--= `resources/views/plain.php`/ missing? --}}
@includeWhen(true, 'plain') @includeFirst(['missing', 'plain']) {{--= `resources/views/plain.php`/ missing? `resources/views/plain.php`/ --}}
@each('plain', [], 'x', 'raw|none') @include($y ? 'plain' : 'dark') {{--= `resources/views/plain.php`/ `resources/views/plain.php`/ `themes/dark/dark.blade.php`/ --}}
@include('double') @include('twice') @include('alone') {{--= double? `themes/dark/twice.blade.php`/ alone? --}}
@include('part') @include('errors::404') @include('shop::cart') {{--= part? `resources/views/errors/404.blade.php`/ `resources/views/vendor/shop/cart.blade.php`/ --}}
@component('plain') @endcomponent @include('other::plain') @include('shop::plain') {{--= `resources/views/plain.php`/ `other::plain`? `shop::plain`? --}}
",
        ),
        (
            "app/Http/Page.php",
            r"use Illuminate\Support\Facades\{Route, View};       //=
use Illuminate\Mail\Mailables\Content;                //=
view('plain', ['x' => 1]); view()->first(['missing', 'plain']); //= `resources/views/plain.php`/ missing? `resources/views/plain.php`/
view('/layouts/app'); view('shop::/cart'); //= `resources/views/layouts/app.blade.php`/ `resources/views/vendor/shop/cart.blade.php`/
View::make('layouts.app'); \View::exists('plain'); Route::view('/plain', 'plain'); //= `resources/views/layouts/app.blade.php`/ `resources/views/plain.php`/ `resources/views/plain.php`/
new Content(markdown: 'plain', with: ['plain']); View::composer('*', 'plain'); //= `resources/views/plain.php`/
response()->view('plain'); $x->view('missing'); $x->make('plain'); view($x); //= view? `resources/views/plain.php`/ x? view? x? x?
$x->markdown('plain')->text('layouts.app'); $x->text('plain'); //= x? `resources/views/plain.php`/ `resources/views/layouts/app.blade.php`/ x?
Mail::send(['html' => 'light', 'text' => 'plain'], []); $x->assertViewIs('light'); //= `themes/light/light.blade.php`/ `resources/views/plain.php`/ x? `themes/light/light.blade.php`/
class Own { function view($x) {} function f() { $this->view('plain'); } }     //= Own#view().
use Filament\Forms\Components\Grid as Base;
class Preview extends Base {
    protected string $view = 'layouts.app'; //= `resources/views/layouts/app.blade.php`/
    protected string $label = 'layouts.app'; //=
}
class Other extends Own {
    protected string $view = 'layouts.app'; //=
}
",
        ),
    ]);
}

#[test]
fn view_getters_link_only_returned_literals_to_unique_templates() {
    let report = "app/Transformers/Report.php";
    let cash = "resources/views/reports/cash-flow-pdf.blade.php";
    let summary = "resources/views/reports/summary-pdf.blade.php";
    let source = r#"<?php
abstract class Report {
    public function getPdfView(): string {
        $callback = function () { return 'reports.summary-pdf'; };
        return 'reports.cash-flow-pdf';
    }
    public function getSummaryPdfView(): string { return "reports.summary-pdf"; }
    public function getView(): string { return 'reports/summary-pdf'; }
    public function getTitle(): string { return 'reports.cash-flow-pdf'; }
    public function getPreview(): string { return 'reports.cash-flow-pdf'; }
    public function getMissingView(): string { return 'reports.missing'; }
    public function getOtherView(): string { return 'reports.cash-flow-pdf' . '-other'; }
    public function getListView(): mixed { return 'reports.summary-pdf'; }
    public function getCustomView($key): string { return 'reports.summary-pdf'; }
    public static function getDefaultView(): string { return 'reports.summary-pdf'; }
}
function getPdfView(): string { return 'reports.cash-flow-pdf'; }"#;
    let mut files: check::Texts = [
        (report, source),
        (cash, ""),
        (summary, ""),
        (
            "config/view.php",
            "<?php return ['paths' => [resource_path('views'), base_path('theme')]];",
        ),
    ]
    .map(|(path, text)| (path.to_owned(), text.to_owned()))
    .into();
    let run = check::run(&Php, &files, None);
    let doc = &run.documents[report];
    let references = doc
        .occurrences
        .iter()
        .filter(|occ| !occ.is_definition)
        .map(|occ| {
            let place = occ.place;
            let line = source
                .lines()
                .nth(place.start_line as usize)
                .expect("source line");
            let text = &line[place.start_column as usize..place.end_column as usize];
            (place.start_line, text, &doc.symbols[occ.symbol as usize])
        });
    let target = &run.documents[cash].symbols[0];
    assert_eq!(
        references.collect::<Vec<_>>(),
        [
            (4, "reports.cash-flow-pdf", target),
            (6, "reports.summary-pdf", &run.documents[summary].symbols[0]),
            (7, "reports/summary-pdf", &run.documents[summary].symbols[0]),
        ]
    );

    // A competing view root invalidates the unchanged getter without choosing either file.
    let other = "theme/reports/cash-flow-pdf.blade.php";
    files.insert(other.into(), String::new());
    let changed = check::run(&Php, &files, Some(&run));
    let symbols = &changed.documents[report].symbols;
    assert!(!symbols.contains(target));
    assert!(!symbols.contains(&changed.documents[other].symbols[0]));
    assert!(symbols.contains(&frigg_scip::open_symbol(&Php, "reports.cash-flow-pdf")));
}

#[test]
fn filament_view_defaults_follow_local_parent_edits() {
    let report = "app/Filament/Reports/CashFlowStatement.php";
    let view = "resources/views/filament/company/pages/reports/cash-flow-statement.blade.php";
    let source = r"<?php namespace App\Filament\Reports;
class CashFlowStatement extends BaseReportPage {
    protected static string $view = 'filament.company.pages.reports.cash-flow-statement';
}";
    let mut files: check::Texts = [
        (report, source),
        (view, ""),
        (
            "app/Filament/Reports/BaseReportPage.php",
            r"<?php namespace App\Filament\Reports; abstract class BaseReportPage extends ReportPage {}",
        ),
    ]
    .map(|(path, text)| (path.to_owned(), text.to_owned()))
    .into();
    let line = source.lines().nth(2).expect("view default");
    let target = format!("frigg php . . `{view}`/");
    // Only the grandparent's import changes. Nothing declares the vendor class.
    let mut previous = None;
    for (parent, linked) in [
        (r"Filament\Pages\Page", true),
        (r"App\Filament\Pages\Page", false),
        (r"App\Filament\Reports\BaseReportPage", false), // cycle
        (r"Filament\Pages\Page", true),
    ] {
        files.insert(
            "app/Filament/Reports/ReportPage.php".into(),
            format!(
                r"<?php namespace App\Filament\Reports;
use {parent} as Page;
abstract class ReportPage extends Page {{}}"
            ),
        );
        let run = check::run(&Php, &files, previous.as_ref());
        assert_eq!(run.summary.unfinished, 0, "{parent}");
        let doc = &run.documents[report];
        let references = doc.occurrences.iter().filter_map(|occ| {
            let place = occ.place;
            if occ.is_definition || place.start_line != 2 {
                return None;
            }
            let text = &line[place.start_column as usize..place.end_column as usize];
            Some((text, doc.symbols[occ.symbol as usize].as_str()))
        });
        let expected = linked.then_some((
            "filament.company.pages.reports.cash-flow-statement",
            target.as_str(),
        ));
        assert_eq!(
            references.collect::<Vec<_>>(),
            expected.as_slice(),
            "{parent}"
        );
        previous = Some(run);
    }
}

#[test]
fn components_have_names() {
    let class = |name: &str| format!("namespace App\\View\\Components{name} {{}}");
    expect(&[
        (
            "composer.json",
            r#"{"autoload": {"psr-4": {"App\\": "app/"}}}"#,
        ),
        ("app/View/Components/Alert.php", &class("; class Alert")),
        (
            "app/View/Components/Nav/MainMenu.php",
            &class("\\Nav; class MainMenu"),
        ),
        (
            "app/View/Components/Card/Card.php",
            &class("\\Card; class Card"),
        ),
        ("resources/views/components/alert.blade.php", ""),
        ("resources/views/components/button.blade.php", ""),
        ("resources/views/components/given.blade.php", ""),
        ("resources/views/components/taken.blade.php", ""),
        ("resources/views/components/form/index.blade.php", ""),
        ("resources/views/components/form/row.blade.php", ""),
        ("resources/views/components/table/table.blade.php", ""),
        ("resources/views/panels/box.blade.php", ""),
        ("ui/chip.blade.php", ""),
        ("ui/side.blade.php", ""),
        ("ui/tabs/index.blade.php", ""),
        ("other/tabs.blade.php", ""),
        ("other/lone.blade.php", ""),
        ("resources/views/panels/cart.blade.php", ""),
        ("shop/views/components/cart.blade.php", ""),
        (
            "shop/Parts/BigCart.php",
            r"namespace Shop\Parts; class BigCart {}",
        ),
        (
            "shop/Provider.php",
            r"use Shop\Parts\BigCart; use Illuminate\Support\Facades\Blade; //= Shop/Parts/BigCart#
Blade::component('basket', BigCart::class); Blade::component(BigCart::class, 'big'); //= Shop/Parts/BigCart# Shop/Parts/BigCart#
Blade::componentNamespace('Shop\\Parts', 'shop');
Blade::anonymousComponentPath(dirname(__DIR__).'/ui'); Blade::anonymousComponentPath(__DIR__.'/../ui', 'ui');
Blade::anonymousComponentPath(__DIR__.'/../other', $prefix);
Blade::anonymousComponentNamespace('panels', 'panel');
Blade::anonymousComponentNamespace('panels', 'shop');
$this->loadViewsFrom(__DIR__.'/views', 'shop');
Blade::component('panels.box', 'crate'); Blade::component('taken', $class); //= `resources/views/panels/box.blade.php`/ class?
Blade::component($unknown, 'given'); Livewire::component('form', BigCart::class); //= unknown? Shop/Parts/BigCart#
Blade::components(['panels.box' => 'chest', BigCart::class], 'my'); //= Shop/Parts/BigCart#
$this->loadViewComponentsAs('our', [\App\View\Components\Nav\MainMenu::class, 'cart' => BigCart::class]); //= App/View/Components/Nav/MainMenu# Shop/Parts/BigCart#",
        ),
        (
            "tests/a.php",
            "Blade::component('alert', Shop\\Parts\\BigCart::class); Blade::component('missing', Shop\\Parts\\BigCart::class); //= Shop/Parts/BigCart# Shop/Parts/BigCart#",
        ),
        (
            "tests/a.blade.php",
            "<x-alert/> <x-missing/> <x-big/> {{--= Shop/Parts/BigCart# Shop/Parts/BigCart# Shop/Parts/BigCart# --}}",
        ),
        (
            "resources/views/a.blade.php",
            r#"<x-alert type="x"></x-alert> <x-nav.main-menu/>       {{--= App/View/Components/Alert# App/View/Components/Alert# App/View/Components/Nav/MainMenu# --}}
<x-card/> <x-button/> <x-form/> <x-form.row/> <x-table/> {{--= App/View/Components/Card/Card# `resources/views/components/button.blade.php`/ `resources/views/components/form/index.blade.php`/ `resources/views/components/form/row.blade.php`/ `resources/views/components/table/table.blade.php`/ --}}
<x-basket/> <x-big/> <x-shop::big-cart/> <x-shop::cart/> {{--= Shop/Parts/BigCart# Shop/Parts/BigCart# Shop/Parts/BigCart# `shop/views/components/cart.blade.php`/ --}}
<x-crate/> <x-my-chest/> <x-my-big-cart/> <x-our-nav:main-menu/> <x-our-cart/> {{--= `resources/views/panels/box.blade.php`/ `resources/views/panels/box.blade.php`/ Shop/Parts/BigCart# App/View/Components/Nav/MainMenu# Shop/Parts/BigCart# --}}
<x-given/> <x-taken/>                                 {{--= given? taken? --}}
<x-shop::box/> <x-tabs/> <x-ui::tabs/> <x-lone/>      {{--= `resources/views/panels/box.blade.php`/ tabs? `ui/tabs/index.blade.php`/ `other/lone.blade.php`/ --}}
<x-chip/> <x-ui::side/> <x-panel::box/> <x-missing/>  {{--= `ui/chip.blade.php`/ `ui/side.blade.php`/ `resources/views/panels/box.blade.php`/ missing? --}}
<x-slot name="a"> <x-slot:b> <livewire:cart :item="App\View\Components\Alert::class"/> {{--= cart? App/View/Components/Alert# --}}
<x-alert :one="new Shop\Parts\BigCart" ::two="Shop\Parts\BigCart" x-bind:a="Shop\Parts\BigCart"/> <p :a="Shop\Parts\BigCart"> {{--= App/View/Components/Alert# Shop/Parts/BigCart# --}}
@if (true) <p @class(['a' => Shop\Parts\BigCart::class]) @if (true) class="a" @endif> @endif {{--= Shop/Parts/BigCart# --}}
"#,
        ),
    ]);
}

/// Livewire maps `nav.main-menu` to `Nav\MainMenu` under its configured namespace.
#[test]
fn livewire_components_have_names() {
    let composer = (
        "composer.json",
        r#"{"autoload": {"psr-4": {"App\\": "app/", "Shop\\": "shop/"}}}"#,
    );
    expect(&[
        composer,
        (
            "app/Livewire/all.php",
            r"namespace App\Livewire; class Form {} class Both {}
namespace App\Livewire\Nav; class MainMenu { function nav() {} }
namespace App\Livewire\Posts; class Index {}
namespace App\Livewire\Cart; class Cart {}",
        ),
        (
            "app/Http/Livewire/all.php",
            r"namespace App\Http\Livewire; class Old {} class Both {}",
        ),
        ("shop/Basket.php", r"namespace Shop; class Basket {}"),
        (
            "app/Provider.php",
            r"use Shop\Basket; use Livewire\Livewire;             //= Shop/Basket#
Livewire::component('basket', Basket::class); Livewire::component('nav.other', Basket::class); //= Shop/Basket# Shop/Basket#
Livewire::component('form', $class); Livewire::component('lost', \Vendor\Lost::class);",
        ),
        (
            "resources/views/a.blade.php",
            r"<livewire:nav.main-menu/> @livewire('nav.main-menu', ['a' => 1]) <livewire:old></livewire:old> {{--= App/Livewire/Nav/MainMenu# App/Livewire/Nav/MainMenu# App/Http/Livewire/Old# App/Http/Livewire/Old# --}}
<livewire:posts/> <livewire:posts.index/> <livewire:cart/> {{--= App/Livewire/Posts/Index# App/Livewire/Posts/Index# App/Livewire/Cart/Cart# --}}
<livewire:basket/> @livewire('nav.other') @livewire(Shop\Basket::class) {{--= Shop/Basket# Shop/Basket# Shop/Basket# --}}
<livewire:both/> <livewire:form/> <livewire:lost/>    {{--= both? form? lost? --}}
<livewire:nav.missing/> <livewire:shop::basket/> @livewire($name) {{--= `nav.missing`? `shop::basket`? --}}
",
        ),
    ]);
    for (namespace, wanted) in [("'Shop\\\\Parts'", "Shop/Parts/Form#"), ("$own", "form?")] {
        expect(&[
            composer,
            (
                "app/Livewire/Form.php",
                r"namespace App\Livewire; class Form {}",
            ),
            (
                "shop/Parts/Form.php",
                r"namespace Shop\Parts; class Form {}",
            ),
            (
                "config/livewire.php",
                &format!("return ['class_namespace' => {namespace}];"),
            ),
            (
                "resources/views/a.blade.php",
                &format!("<livewire:form/> {{{{--= {wanted} --}}}}\n"),
            ),
        ]);
    }
}

#[test]
fn livewire_actions_share_method_symbols_and_follow_render_edits() {
    let comments = "app/Http/Livewire/Comments.php";
    let sort = "app/Traits/LivewireSort.php";
    let view = "resources/views/livewire/comments.blade.php";
    let source = r"<?php namespace App\Http\Livewire;
use Livewire\Component;
use App\Traits\LivewireSort;
class Comments extends Component {
    use LivewireSort, \Livewire\WithPagination;
    public array $filters = [];
    final public function postComment() {}
    final public function loadMore() {}
    final public function render(): \Illuminate\Contracts\View\View {
        return view('livewire.comments', ['comments' => []]);
    }
}";
    let template = r#"        <form wire:submit="postComment"></form>
<button title="Ö" wire:click.prevent = '  loadMore  '></button>
                        <th wire:click="sortBy('created_at')"></th>
<input title="Ö" wire:model.live.debounce.250ms = '  filters.0.name  ' />"#;
    let mut files = [
        (comments, source),
        (sort, r"<?php namespace App\Traits; trait LivewireSort { final public function sortBy(string $field) {} }"),
        (view, template),
    ]
    .map(|(path, text)| (path.to_owned(), text.to_owned()))
    .into();
    let run = check::run(&Php, &files, None);
    let doc = &run.documents[view];
    let wanted = [
        (comments, "postComment"),
        (comments, "loadMore"),
        (sort, "sortBy"),
        (comments, "filters"),
    ];
    let references = &doc.occurrences[1..]; // Omit the file definition.
    assert_eq!(references.len(), wanted.len());
    for (line, (path, name)) in wanted.into_iter().enumerate() {
        let php = &run.documents[path];
        let reference = references[line];
        let symbol = &doc.symbols[reference.symbol as usize];
        assert!(!reference.is_definition);
        assert!(
            php.declarations
                .iter()
                .any(|d| { d.name == name && &php.symbols[d.symbol as usize] == symbol })
        );
        let text = template.lines().nth(line).expect(name);
        let start = text.find(name).expect(name);
        assert_eq!(reference.place.start_line, line as u32);
        assert_eq!(reference.place.start_column, start as u32);
        assert_eq!(reference.place.end_column, (start + name.len()) as u32);
    }
    // A competing renderer invalidates the unchanged Blade file, even for unique member names.
    let other = r"<?php class Another extends \Livewire\Component {
        function render() { return view('livewire/comments'); }
    }";
    files.insert("app/Another.php".into(), other.into());
    let shared = check::run(&Php, &files, Some(&run));
    let symbols = &shared.documents[view].symbols;
    assert!(
        !symbols
            .iter()
            .any(|s| s.ends_with("().") || s.ends_with("#$filters."))
    );
    for name in ["postcomment", "loadmore", "sortby", "filters"] {
        assert!(symbols.contains(&format!("frigg open php . {name}.")));
    }
    files.insert(
        "app/Another.php".into(),
        other.replace("livewire/comments", "other"),
    );
    let changed = check::run(&Php, &files, Some(&shared));
    assert_eq!(changed.documents[view], run.documents[view]);
}

#[test]
fn livewire_layout_calls_keep_the_returned_view_as_the_action_owner() {
    expect(&[
        (
            "app/Http/Livewire/TorrentDownloadSearch.php",
            r"trait LivewireSort { public function sortBy(string $field) {} }
class TorrentDownloadSearch extends \Livewire\Component {
    use LivewireSort;
    public function render() {
        if ($this->preview) return view('preview')->replace()->section('content');
        return view('livewire.torrent-download-search', ['downloads' => []])
            ->extends('layout.default')->section('content');
    }
}",
        ),
        (
            "resources/views/livewire/torrent-download-search.blade.php",
            r#"<th wire:click="sortBy('created_at')"></th> {{--= LivewireSort#sortBy(). --}}"#,
        ),
        (
            "resources/views/layout/default.blade.php",
            r#"<th wire:click="sortBy('id')"></th> {{--= sortby? --}}"#,
        ),
        (
            "resources/views/preview.blade.php",
            r#"<th wire:click="sortBy('id')"></th> {{--= sortby? --}}"#,
        ),
    ]);
}

#[test]
fn livewire_models_bind_only_static_paths_to_public_instance_properties() {
    expect(&[
        (
            "app/Http/Livewire/Search.php",
            r"/** @property string $virtual */
class Search extends \Livewire\Component {
    public string $groupBy = 'none';
    public string $torrentDownloadType = '';
    public string $from = '' { set(string $value) { $this->from = $value; } }
    public string $until = '';
    protected $hidden;
    private $secret;
    public static $shared;
    function sortBy() {}
    function render() { return view('downloads')->extends('layout')->section('content'); }
}",
        ),
        (
            "resources/views/downloads.blade.php",
            r#"@section('page', 'downloads')
<input id="groupBy" wire:target="groupBy" /> {{--= --}}
<select wire:model.live="groupBy"></select> {{--= Search#$groupBy. --}}
<input wire:model.live="torrentDownloadType" /> {{--= Search#$torrentDownloadType. --}}
<input wire:model.live="from" /><input wire:model='until' /> {{--= Search#$from. Search#$until. --}}
<input wire:model="GroupBy" /><input wire:model="sortBy" /> {{--= --}}
<input wire:model="hidden" /><input wire:model="secret" /> {{--= hidden? secret? --}}
<input wire:model="shared" /><input wire:model="virtual" /> {{--= shared? virtual? --}}
<input wire:model="groupBy()" /><input wire:model="$parent.groupBy" /> {{--= --}}
<input wire:model..live="groupBy" /><input wire:model="groupBy..name" /> {{--= --}}
<input wire:model="{{ $field }}" /><input wire:model="groupBy.{{ $index }}" /> {{--= --}}
<!-- <input wire:model="from" /> --> <script>'<input wire:model="until" />'</script> {{--= --}}"#,
        ),
        (
            "resources/views/layout.blade.php",
            r#"<input wire:model="groupBy" /> {{--= groupby? --}}"#,
        ),
    ]);
}

#[test]
fn livewire_actions_require_a_public_method_and_a_real_component_owner() {
    expect(&[
        (
            "app/Livewire/Panel.php",
            r"namespace App\Livewire;
trait Actions { function apply() {} }
class Panel extends \Livewire\Component {
    use Actions;
    function save() {}
    protected function hidden() {}
    private function secret() {}
    public static function util() {}
    function other() { return view('livewire.panel'); }
    function render() {
        $callback = function () { return view('livewire.panel'); };
        return view('custom.form');
    }
}
class Ordinary { function save() {} function render() { return view('livewire.panel'); } }",
        ),
        (
            "resources/views/custom/form.blade.php",
            r#"<button wire:click="save({{ $id }})" /> {{--= App/Livewire/Panel#save(). --}}
<input wire:keydown.enter="apply()" /> {{--= App/Livewire/Actions#apply(). --}}
<div wire:model.live="save" wire:target="save" wire:click="$refresh" /> {{--= --}}
<!-- <button wire:click="save" /> --> <script>'<button wire:click="save" />'</script> {{--= --}}
<div wire:click="hidden" wire:submit="secret" wire:init="util" /> {{--= hidden? secret? util? --}}
<button wire:click="{{ $action }}" /> {{--= apply?|other?|save? --}}"#,
        ),
        (
            "resources/views/livewire/panel.blade.php",
            r#"<button wire:click="save" /> {{--= save? --}}"#,
        ),
    ]);
}

/// Template columns count source bytes, including multibyte prefixes.
#[test]
fn places_are_those_of_the_template() {
    for (start, end) in [("", "\n"), ("\u{feff}", "\r\n")] {
        let template = [
            "<p title=\"Zoë\">Ünï → {{ größe() }} — {{ user()->name }} ☃ {{ user()->run() }}</p>",
            "{{",
            "    collect([",
            "        'ä' => user()->friend,",
            "        'ö' => user()",
            "            ->run(),",
            "    ])",
            "}} ß {!! user()->name !!}",
            "@foreach (",
            "    user()->all",
            "    as $one)",
            "  é <x-knopf :größe=\"$one->friend",
            "      ->name\" /> {{ $one->name }}",
            "@endforeach",
            "@php",
            "    // ñ",
            "    $two = user();",
            "@endphp",
            "<script>",
            "  'ä' + {{ $two->name }}",
            "</script>",
            "@include('köpfe.oben', ['ü' => $two->run()])",
        ];
        let template = start.to_owned() + &template.join(end) + end;
        let texts = [
            ("app/User.php", format!("<?php\n{USER}")),
            (
                "app/helpers.php",
                "<?php\nfunction user(): \\App\\Models\\User {} function größe() {}".to_owned(),
            ),
            ("resources/views/a.blade.php", template.clone()),
            ("resources/views/köpfe/oben.blade.php", String::new()),
            ("resources/views/components/knopf.blade.php", String::new()),
        ];
        let texts = texts.map(|(path, text)| (path.to_owned(), text));
        let run = check::run(&Php, &texts.into(), None);
        let document = &run.documents["resources/views/a.blade.php"];
        let lines = template.split('\n').collect::<Vec<_>>();
        let mut found = Vec::new();
        for occurrence in &document.occurrences[1..] {
            let place = occurrence.place;
            assert_eq!(place.start_line, place.end_line);
            let line = lines[place.start_line as usize];
            let text = &line[place.start_column as usize..place.end_column as usize];
            let symbol = &document.symbols[occurrence.symbol as usize];
            if symbol.starts_with("frigg outside ") {
                continue;
            }
            let symbol = symbol.rsplit([' ', '/', '#']).find(|part| !part.is_empty());
            found.push((place.start_line, text, symbol.unwrap_or_default()));
        }
        let wanted = [
            (0, "größe", "`größe`()."),
            (0, "user", "user()."),
            (0, "name", "$name."),
            (0, "user", "user()."),
            (0, "run", "run()."),
            (3, "user", "user()."),
            (3, "friend", "$friend."),
            (4, "user", "user()."),
            (5, "run", "run()."),
            (7, "user", "user()."),
            (7, "name", "$name."),
            (9, "user", "user()."),
            (9, "all", "$all."),
            (10, "$one", "0"),
            (11, "knopf", "knopf.blade.php`"),
            (11, "$one", "0"),
            (11, "friend", "$friend."),
            (12, "name", "$name."),
            (12, "$one", "0"),
            (12, "name", "$name."),
            (16, "$two", "1"),
            (16, "user", "user()."),
            (19, "$two", "1"),
            (19, "name", "$name."),
            (21, "köpfe.oben", "oben.blade.php`"),
            (21, "$two", "1"),
            (21, "run", "run()."),
        ];
        assert_eq!(found, wanted);
    }
}

/// A template definition and cross-file references must share a symbol.
#[test]
fn templates_have_one_symbol() {
    let long = format!("resources/views/{}long.blade.php", "a/".repeat(90));
    let name = format!("{}long", "a.".repeat(90));
    let texts = [
        ("resources/views/x/y.blade.php", String::new()),
        (&*long, String::new()),
        ("a.php", format!("<?php\nview('x.y');\nview('{name}');")),
    ];
    let texts = texts.map(|(path, text)| (path.to_owned(), text));
    let run = check::run(&Php, &texts.into(), None);
    let symbols = |path: &str| run.documents[path].symbols.clone();
    let own = &symbols("resources/views/x/y.blade.php")[0];
    assert!(symbols("a.php").contains(own), "{:?}", symbols("a.php"));
    // Truncating a long path could alias another template's symbol.
    assert!(
        symbols("a.php")
            .iter()
            .any(|symbol| symbol.contains("frigg open php"))
    );
}
