//! A continued run says the same as a fresh one, whatever was edited in between.

use frigg_scip::check::{self, Texts};
use frigg_scip_php::Php;

/// Every part of a file with its variants. An edit exchanges or removes one.
type Parts<'a> = &'a [(&'a str, &'a [&'a [&'a str]])];

const CLASSES: Parts<'_> = &[
    (
        "app/Model.php",
        &[
            &[
                "<?php\nnamespace App;\n",
                "<?php\nnamespace Lib;\n",
                "<?php\n",
            ],
            &[
                "use Lib\\Base;\n",
                "use App\\Other as Base;\n",
                "use Base;\n",
            ],
            &[
                "/** @mixin Query */\n",
                "/** @mixin \\Lib\\Query<Model> */\n",
                "/** @method Query scope() */\n",
                "/** @property \\Lib\\Query $query */\n",
                "/** @mixin Query\n * @mixin \\Lib\\Base */\n",
            ],
            &[
                "class Model extends Base {\n",
                "class Model {\n",
                "abstract class Model extends Base implements Runs {\n",
                "abstract class Model implements Runs, \\Lib\\Walks {\n",
                "enum Model: string { case One = 'a';\n",
            ],
            &[
                "use Sees;\n",
                "use Sees, Hears { Sees::look insteadof Hears; Hears::look as protected listen; }\n",
                "use \\Lib\\Sees { look as watch; }\n",
                "use \\Lib\\Sees { look as private; look as make; }\n",
            ],
            &[
                "public ?Query $query;\n",
                "/** @var Query|null */ public $query;\n",
                "/** @var Query[] */ protected static array $query;\n",
            ],
            &[
                "public function run(): static { return $this; }\n",
                "private function run() { return new Query; }\n",
                "/** @return Query<Model> */ public static function run() {}\n",
                "abstract function run(Query $query): self;\n",
            ],
            &[
                "const LIMIT = Query::LIMIT;\n",
                "const Query LIMIT = new Query;\n",
            ],
            &[
                "const KIND = Query::class; public static function make() { return new Query; }\n",
                "const string KIND = self::class; private static function make() { return new self; }\n",
            ],
            &[
                "function above(Below $below) { (new (static::KIND))->first(); static::make()->first(); $below->make()->run(); (new ($below::KIND))->run(); }\n",
            ],
            &[
                "public function __call($name, $values) { return $this; }\n",
                "public function __get($name) {}\n",
            ],
            &[
                "}\n",
                "}\nclass Query {}\n",
                "}\nclass Model { public Base $query; }\n",
                "}\nif (X) { class Query { function first(): Model {} } } else { class Query {} }\n",
            ],
        ],
    ),
    (
        "app/Below.php",
        &[
            &["<?php\nnamespace App;\n"],
            &[
                "class Below extends Middle {\n",
                "class Below extends Model { use Makes;\n",
                "class Below extends Model { public function b( \n",
            ],
            &["const KIND = Model::class;\n"],
            &[
                "static function make() { return new Model; }\n",
                "protected static function make(): Model {}\n",
            ],
            &[
                "}\nclass Middle extends Model {}\ntrait Makes { static function make() { return new self; } }\n",
            ],
        ],
    ),
    (
        "lib/Base.php",
        &[
            &[
                "<?php\nnamespace Lib;\n",
                "<?php\nnamespace App;\n",
                "<?php\n",
            ],
            &[
                "class Base {\n",
                "class Base extends Query {\n",
                "interface Base {\n",
                "class Other {\n",
                "trait Base {\n",
            ],
            &["use Sees;\n"],
            &["public function __call($name, $values) { return new Query; }\n"],
            &[
                "public function run(): Query { return new Query; }\n",
                "/** @return static|null */ public function run();\n",
                "protected function run(int $a = 1) {}\n",
            ],
            &[
                "/** @var \\App\\Model */ public $query;\n",
                "public Base $query;\n",
            ],
            &[
                "public function look(): \\App\\Model {}\n",
                "public function start(): void {}\n",
            ],
            &[
                "}\n",
                "}\nclass_alias(Base::class, 'Lib\\Other');\n",
                "}\nclass_alias('App\\Model', 'Base');\n",
                "}\nfunction alias() { class_alias('App\\Model', 'Base'); }\n",
            ],
        ],
    ),
    (
        "lib/Sees.php",
        &[
            &["<?php\nnamespace Lib;\n", "<?php\nnamespace App;\n"],
            &["trait Sees {\n", "class Sees {\n"],
            &[
                "public function look(): static { return $this->run(); }\n",
                "abstract public function run(): Query;\n",
                "/** @return self */ public function look() { $this->query->first(); self::LIMIT; }\n",
            ],
            &["public parent $query;\n", "private Query $query;\n"],
            &[
                "}\n",
                "}\ntrait Hears { function look(): Query {} function listen() {} }\n",
            ],
        ],
    ),
    (
        "lib/Query.php",
        &[
            &["<?php\nnamespace Lib;\n", "<?php\nnamespace App;\n"],
            &[
                "/** @template T of \\App\\Model */\n",
                "/** @template T\n * @extends \\ArrayIterator<int, T> */\n",
                "/** @property \\App\\Model $model */\n",
            ],
            &[
                "class Query {\n",
                "class Query extends \\ArrayIterator {\n",
                "class Query implements \\IteratorAggregate, Runs {\n",
                "if (!class_exists('Lib\\Query')) {\nclass Query {\n",
            ],
            &["const LIMIT = 1;\n", "case LIMIT;\n"],
            &[
                "/** @return T */ public function first() {}\n",
                "public function first(): ?\\App\\Model {}\n",
                "/** @template U @param U $value @return U */ public function first($value = null) {}\n",
            ],
            &[
                "/** @param \\Closure(T): void $then @return $this */ public function each($then) {}\n",
                "/** @param callable(self, T): mixed $then */ public function each(callable $then): self {}\n",
            ],
            &[
                "public function __invoke(): Query { return $this; }\n",
                "public function getIterator(): \\Iterator { yield new Query; }\n",
            ],
            &["}\n", "}}\n"],
        ],
    ),
    (
        "lib/Runs.php",
        &[
            &["<?php\nnamespace App;\n", "<?php\nnamespace Lib;\n"],
            &[
                "interface Runs {\n",
                "interface Runs extends \\Countable {\n",
                "interface Runs extends Walks {\n",
            ],
            &[
                "/** @return \\App\\Model */ public function run();\n",
                "const LIMIT = 2;\n",
            ],
            &["}\n"],
            &[
                "interface Walks { /** @param \\App\\Model $on\n * @return \\Lib\\Query */ function run($on); }\n",
                "interface Walks extends Runs { function look(); }\n",
                "trait Hears { function look(): Walks {} }\n",
            ],
        ],
    ),
    (
        "app/use.php",
        &[
            &[
                "<?php\nnamespace App;\n",
                "<?php\nnamespace Other;\nuse App\\{Model, Runs}; use Lib\\{Query, Base};\n",
            ],
            &[
                "$model = new Model; $model->run()->run(); Model::run(); Model::LIMIT; Model::One->value;\n",
            ],
            &[
                "function f(Model $model, \\Lib\\Query $query) { $model->query->first()->run(); $query->each(fn($one) => $one->run()); $query()->model->look(); }\n",
            ],
            &[
                "foreach (new \\Lib\\Query as $one) { $one->run(); } $model->scope()->first(new Model)->run();\n",
            ],
            &[
                "class Child extends Model { function run(): Query { parent::run(); $this->look(); $this->watch(); $this->listen(); self::LIMIT; return $this->query; } }\n",
                "class Child implements Runs, \\Lib\\Walks { use \\Lib\\Sees, \\Lib\\Hears; function run($on) { $on->run()->first(); $this->look()->run(); } }\n",
                "class Child extends Base { function own(Model $model) { $model->run()->first(); $model->query; $model->listen(); } }\n",
                "class Child extends \\Vendor\\Test { use \\Lib\\Sees; protected function run() { return (new Model)->run(); } }\n",
            ],
            &[
                "if ($x instanceof Runs) { $x->run(); } elseif ($x instanceof \\Lib\\Other || $x instanceof \\Base) { $x->run(); $x->start(); }\n",
            ],
        ],
    ),
];

const FUNCTIONS: Parts<'_> = &[
    (
        "composer.json",
        &[&[
            "{\"autoload\": {\"psr-4\": {\"App\\\\\": \"src/\"}, \"files\": [\"src/functions.php\"]}}",
            "{\"autoload\": {\"psr-4\": {\"App\\\\\": \"old/\"}}}",
            "{\"autoload\": {\"files\": [\"old/functions.php\"]}}",
            "{",
        ]],
    ),
    (
        "old/composer.json",
        &[&[
            "{\"autoload\": {\"psr-4\": {\"App\\\\\": \"\"}}}",
            "{\"autoload-dev\": {\"psr-0\": {\"App\\\\\": \"\"}, \"files\": [\"functions.php\"]}}",
        ]],
    ),
    (
        "src/functions.php",
        &[
            &["<?php\nnamespace App;\n", "<?php\n"],
            &[
                "function make(): One { return new One; }\n",
                "/** @return One[] */ function make(One ...$all) {}\n",
                "if (!function_exists('make')) { function make() { return new One; } }\n",
            ],
            &[
                "function str_contains(One $one): One { return $one; }\n",
                "if (true) { function str_contains() {} }\n",
            ],
            &[
                "const LIMIT = 1;\n",
                "define('App\\LIMIT', new One);\n",
                "define('LIMIT', One::class);\n",
            ],
            &["const E_ALL = 1;\n"],
        ],
    ),
    (
        "old/functions.php",
        &[
            &["<?php\nnamespace App;\n", "<?php\n"],
            &[
                "function make(): Two { return new Two; }\n",
                "/** @template T @param class-string<T> $name @return T */ function make(string $name) {}\n",
            ],
            &["const LIMIT = 1;\n", "function limit() {}\n"],
        ],
    ),
    (
        "src/One.php",
        &[&[
            "<?php\nnamespace App;\nclass One { function run(): Two {} }\n",
            "<?php\nclass One { function run() {} }\n",
            "<?php\nnamespace App;\nclass One extends Two {}\n",
            "<?php\nnamespace App;\nclass ONE { const LIMIT = 1; }\n",
        ]],
    ),
    (
        "old/alias.php",
        &[&[
            "<?php\nclass_alias('App\\Two', 'App\\One');\n",
            "<?php\nif (!class_exists('App\\One')) { class_alias('App\\Two', 'App\\One'); }\nnamespace App; if (X) { class One {} }\n",
            "<?php\n$name = 'App\\One'; class_alias('App\\Two', $name);\n",
            "<?php\nfunction alias() { class_alias('App\\Two', 'App\\One'); }\n",
            "<?php\nnamespace App;\nif (X) { const LIMIT = 1; function make() {} } else { const LIMIT = 2; function make() {} }\n",
        ]],
    ),
    (
        "old/One.php",
        &[&[
            "<?php\nnamespace App;\nclass One { function run(): One {} }\n",
            "<?php\nnamespace App;\nclass Two { function run(): One {} }\n",
            "<?php\nclass ArrayObject { function run() {} }\nfunction strlen() {}\n",
        ]],
    ),
    (
        "old/Two.php",
        &[
            &["<?php\nnamespace App;\nclass Two { function run(): One {} }\n"],
            &["interface Closure { function run(); }\n"],
        ],
    ),
    (
        "old/use.php",
        &[
            &[
                "<?php\nnamespace App;\n",
                "<?php\n",
                "<?php\nuse function App\\make; use const App\\LIMIT; use App\\{One, Two};\n",
            ],
            &["make()->run(); make(One::class)->run(); make(new One)[0]->run();\n"],
            &["str_contains(new One)->run(); strlen(E_ALL); LIMIT; \\LIMIT; namespace\\LIMIT;\n"],
            &["(new One)->run()->run(); One::LIMIT; new \\ArrayObject; new Closure;\n"],
        ],
    ),
    (
        "src/use.php",
        &[
            &["<?php\nnamespace App;\n", "<?php\n"],
            &[
                "make()->run(); str_contains(new One)->run(); LIMIT->run(); array_map('make', []);\n",
            ],
            &["(new One)->run()->run(); [new Two, 'run']; (new \\ArrayObject)->run();\n"],
        ],
    ),
];

const TEMPLATES: Parts<'_> = &[
    (
        "composer.json",
        &[&[
            "{\"autoload\": {\"psr-4\": {\"App\\\\\": \"app/\"}}}",
            "{\"autoload\": {\"psr-4\": {\"Shop\\\\\": \"app/\"}}}",
            "{",
        ]],
    ),
    ("shop/composer.json", &[&["{}"]]),
    (
        "app/Provider.php",
        &[
            &["<?php\nuse App\\View\\Components\\Alert;\n", "<?php\n"],
            &[
                "$this->loadViewsFrom(__DIR__.'/../shop/views', 'shop');\n",
                "$this->loadViewsFrom(base_path('resources/views'), 'shop');\n",
                "View::addLocation(base_path('shop/views'));\n",
                "View::addNamespace('shop', [__DIR__.'/../shop/views', $path]);\n",
            ],
            &[
                "Blade::component('alert', Alert::class);\n",
                "Blade::component(Alert::class, 'shop::part');\n",
                "Blade::component('part', 'alert');\n",
                "Blade::component($class, 'alert');\n",
                "Blade::components([Alert::class, 'part' => 'item'], 'my');\n",
            ],
            &[
                "Blade::componentNamespace('App\\View\\Components', 'shop');\n",
                "Blade::anonymousComponentNamespace('part', 'shop');\n",
                "Blade::anonymousComponentPath(__DIR__.'/../shop/views');\n",
                "Blade::anonymousComponentPath(__DIR__.'/../shop/views', 'shop');\n",
            ],
            &[
                "Livewire::component('item', Alert::class);\n",
                "Livewire::component('part.item', $class);\n",
            ],
        ],
    ),
    (
        "app/Livewire/Item.php",
        &[&[
            "<?php\nnamespace App\\Livewire;\nclass Item {}\n",
            "<?php\nnamespace App\\Http\\Livewire;\nclass Item {}\n",
            "<?php\nnamespace App\\Livewire;\nclass Item {}\nnamespace App\\Livewire\\Part;\nclass Item {}\n",
        ]],
    ),
    (
        "config/livewire.php",
        &[&[
            "<?php return ['class_namespace' => 'App\\Livewire'];\n",
            "<?php return ['class_namespace' => $class];\n",
        ]],
    ),
    (
        "app/Alert.php",
        &[
            &[
                "<?php\nnamespace App\\View\\Components;\n",
                "<?php\nnamespace Shop\\View\\Components;\n",
            ],
            &["class Alert {\n", "class Item {\n", "class Part {\n"],
            &[
                "public function run(): static { return view('part'); }\n",
                "public static function run(): Alert { return view('shop::part'); }\n",
            ],
            &["}\n"],
        ],
    ),
    (
        "config/app.php",
        &[&[
            "<?php return ['aliases' => ['Short' => App\\View\\Components\\Alert::class, 'Auth' => App\\Models\\Post::class]];\n",
            "<?php return ['aliases' => ['Short' => 'Shop\\View\\Components\\Alert']];\n",
        ]],
    ),
    (
        "config/view.php",
        &[&[
            "<?php return ['paths' => [resource_path('views')]];\n",
            "<?php return ['paths' => [base_path('shop/views')]];\n",
        ]],
    ),
    (
        "resources/views/part.blade.php",
        &[
            &[
                "{{-- @var \\Short $one --}}\n",
                "@props(['one' => new Short])\n",
            ],
            &["{{ $one->run() }} @include('shop::part')\n"],
            &["<x-shop::alert :one=\"$one\"/> @each('part', [], 'one')\n"],
            &["@if ($one)\n", "@foreach ([$one] as $two)\n", "@php\n"],
            &["{{ $one->run()->run() }} {{ $two }}\n", "$one = $two;\n"],
            &["@endif\n", "@endforeach\n", "@endphp\n"],
        ],
    ),
    (
        "resources/views/components/alert.blade.php",
        &[&[
            "{{ Short::run() }} @extends('part')\n",
            "{{ $one->run( }}\n",
        ]],
    ),
    (
        "resources/views/components/item/index.blade.php",
        &[&["<x-alert/> <x-item/>\n"]],
    ),
    (
        "resources/views/vendor/shop/part.blade.php",
        &[&["@component('part') @endcomponent\n"]],
    ),
    (
        "shop/views/part.blade.php",
        &[&[
            "@use('App\\View\\Components\\Alert', 'One')\n@include('part') {{ One::run()->run() }}\n",
        ]],
    ),
    (
        "shop/views/components/part.php",
        &[&["<?php view('part'); view('shop::part');\n"]],
    ),
    (
        "tests/Setup.php",
        &[&[
            "<?php\nBlade::component('part', 'alert'); View::addLocation(__DIR__); view('part');\n",
            "<?php\nBlade::component('App\\View\\Components\\Alert', 'item'); view('use');\n",
        ]],
    ),
    (
        "tests/part.blade.php",
        &[&["<x-alert/> <x-item/> @include('part') @include('shop::part')\n"]],
    ),
    (
        "app/use.blade.php",
        &[
            &["<x-alert/> <x-item/> <x-part/> <x-my-alert/> <x-my-item/>\n"],
            &["<x-shop::part/> <x-shop::alert/> <x-shop::item/>\n"],
            &["@extends('part') @include('shop::part') @include('components.part')\n"],
            &["<livewire:item/> @livewire('part.item')\n"],
            &["{{ Short::run()->run() }} {{ $one?->run() }}\n"],
        ],
    ),
];

const LARAVEL: Parts<'_> = &[
    (
        "composer.json",
        &[&[
            "{\"require\": {\"laravel/framework\": \"^12\"}, \"autoload\": {\"psr-4\": {\"App\\\\\": \"app/\"}}}",
            "{\"require-dev\": {\"illuminate/database\": \"^12\"}, \"autoload\": {\"psr-4\": {\"Shop\\\\\": \"app/\"}}}",
            "{\"require\": {}}",
            "{",
        ]],
    ),
    (
        "app/Models/Post.php",
        &[
            &[
                "<?php\nnamespace App\\Models;\nuse Illuminate\\Database\\Eloquent\\{Builder, Model};\nuse Illuminate\\Database\\Eloquent\\Factories\\HasFactory;\n",
                "<?php\nnamespace Shop;\nuse Illuminate\\Database\\Eloquent\\{Builder, Model};\n",
            ],
            &[
                "#[\\Illuminate\\Database\\Eloquent\\Attributes\\UseFactory(\\Database\\Factories\\OtherFactory::class)]\n",
                "#[\\Illuminate\\Database\\Eloquent\\Attributes\\CollectedBy(Posts::class)]\n",
                "/** @method static Builder|Post drafts()\n * @mixin Helper */\n",
            ],
            &[
                "class Post extends Model {\n",
                "class Post extends Base {\n",
                "class Post extends \\Vendor\\Post {\n",
                "abstract class Post {\n",
            ],
            &[
                "use HasFactory;\n",
                "/** @use HasFactory<\\Database\\Factories\\OtherFactory> */ use HasFactory;\n",
                "use HasFactory { factory as private; }\n",
            ],
            &[
                "protected $casts = ['state' => State::class, 'tag' => TagCast::class];\n",
                "protected function casts() { return ['state' => TagCast::class, 'tag' => 'int']; }\n",
                "protected $casts = [];\n",
            ],
            &[
                "public function author() { return $this->belongsTo(User::class); }\n",
                "public function author(): \\Illuminate\\Database\\Eloquent\\Relations\\BelongsTo { return $this->owner(); }\n",
                "public function getAuthorAttribute(): User {}\n",
                "protected function author(): \\Illuminate\\Database\\Eloquent\\Casts\\Attribute { return \\Illuminate\\Database\\Eloquent\\Casts\\Attribute::get(fn () => new User); }\n",
            ],
            &[
                "public function scopePublished(Builder $query) { return $query->recent(); }\n",
                "#[\\Illuminate\\Database\\Eloquent\\Attributes\\Scope] protected function published($query) { $query->first()->run(); }\n",
            ],
            &[
                "public function run(): static { return $this; }\n",
                "protected function run() { return $this->hasMany(self::class); }\n",
            ],
            &[
                "public function newEloquentBuilder($query): Posts { return new Posts($query); }\n",
                "protected static string $builder = Posts::class;\n",
                "protected static function newFactory() { return \\Database\\Factories\\OtherFactory::new(); }\n",
            ],
            &["}\n"],
        ],
    ),
    (
        "app/Models/rest.php",
        &[
            &[
                "<?php\nnamespace App\\Models;\nuse Illuminate\\Database\\Eloquent\\{Builder, Collection, Model};\n",
                "<?php\nnamespace Shop;\n",
            ],
            &[
                "class User extends \\Illuminate\\Foundation\\Auth\\User { public function posts() { return $this->hasMany(Post::class); } public function run() {} }\n",
                "class User extends Base { public function posts(): Builder {} }\n",
            ],
            &[
                "abstract class Base extends Model { protected $casts = ['tag' => State::class]; public function scopeRecent($query) {} public function owner() { return $this->belongsTo(User::class); } }\n",
                "abstract class Base extends \\Vendor\\Base { public function scopePublished(Builder $query) {} }\n",
            ],
            &[
                "/** @template T of Model\n * @extends Builder<T> */ class Posts extends Builder { public function recent(): static { return $this->where(fn ($query) => $query->recent()); } }\n",
                "class Posts extends Collection { public function recent() { return $this->first(); } }\n",
            ],
            &[
                "enum State: string { case One = 'a'; public function run() {} }\nclass TagCast { public function get(): User {} }\n",
                "class State { public function get(): static {} }\nclass TagCast extends State {}\n",
            ],
            &["/** @property User $author */ class Helper { public function recent(): User {} }\n"],
        ],
    ),
    (
        "database/factories.php",
        &[
            &[
                "<?php\nnamespace Database\\Factories;\nuse Illuminate\\Database\\Eloquent\\Factories\\Factory;\n",
            ],
            &[
                "class PostFactory extends Factory { public function run(): static { return $this->state([]); } }\n",
                "class PostFactory extends Factory { protected $model = \\App\\Models\\User::class; public function run() { return $this->count(2); } }\n",
                "class PostFactory {}\n",
            ],
            &[
                "/** @extends Factory<\\App\\Models\\User> */ class OtherFactory extends Factory { public function run() { return $this; } }\n",
                "class OtherFactory extends PostFactory {}\n",
            ],
            &["class UserFactory extends Factory { public function run() {} }\n"],
        ],
    ),
    (
        "config/auth.php",
        &[&[
            "<?php return ['providers' => ['users' => ['model' => env('X', App\\Models\\Post::class)]]];\n",
            "<?php return ['providers' => ['users' => ['model' => $model]]];\n",
            "<?php return ['providers' => ['users' => ['model' => Shop\\User::class], 'x' => ['model' => App\\Models\\User::class]]];\n",
        ]],
    ),
    (
        "config/app.php",
        &[&[
            "<?php return ['aliases' => ['Auth' => App\\Models\\Post::class]];\n",
            "<?php return ['aliases' => ['Auth' => $class, 'Clock' => App\\Models\\Post::class]];\n",
        ]],
    ),
    (
        "app/Provider.php",
        &[
            &["<?php\n"],
            &[
                "\\Illuminate\\Database\\Eloquent\\Factories\\Factory::guessFactoryNamesUsing(fn ($name) => $name);\n",
                "\\Illuminate\\Database\\Eloquent\\Factories\\Factory::useNamespace('Other\\\\');\n",
            ],
            &[
                "class Clock extends \\Illuminate\\Support\\Facades\\Facade { protected static function getFacadeAccessor() { return App\\Models\\Post::class; } }\n",
            ],
            &[
                "\\Illuminate\\Support\\Str::macro('later', fn () => 1);\n",
                "\\Illuminate\\Support\\Str::macro('sooner', fn () => 1);\n",
            ],
        ],
    ),
    (
        "laravel/Model.php",
        &[
            &["<?php\n"],
            &[
                "namespace Illuminate\\Database\\Eloquent; abstract class Model { static function find(): static {} }\n",
            ],
        ],
    ),
    (
        "app/use.php",
        &[
            &[
                "<?php\nuse App\\Models\\{Post, User};\n",
                "<?php\nuse Shop\\{Post, User};\n",
            ],
            &[
                "Post::factory()->run()->create()->run()->author->run(); Post::factory(2)->run()->make()->recent();\n",
            ],
            &[
                "Post::where('x', 1)->published()->recent()->first()->run(); Post::drafts()->get()->recent()->author; Post::all()->each->run();\n",
            ],
            &[
                "function f(Post $post, User $user) { $post->state->run(); $post->tag->run(); $post->author->posts->first()->run(); $user->posts()->published()->recent(); }\n",
            ],
            &[
                "auth()->user()->run(); Auth::user()->run(); Auth::find(1)->run(); Clock::run()->author; app(User::class)->run(); Post::find(1)->run();\n",
            ],
            &["\\Illuminate\\Support\\Str::later()->sooner();\n"],
        ],
    ),
];

/// Code of which nobody knows what it declares, because that takes too long.
fn endless(name: &str) -> String {
    let (open, close) = (
        "new class { function f() { ".repeat(700),
        "} };".repeat(700),
    );
    format!("<?php\nnamespace App;\nclass {name} {{}}\n{open}{close}")
}

#[test]
fn classes_change_what_other_files_mean() {
    check::edits(&Php, CLASSES, 40);
}

#[test]
fn functions_and_manifests_change_what_other_files_mean() {
    check::edits(&Php, FUNCTIONS, 40);
}

#[test]
fn templates_and_what_names_them_change_what_other_files_mean() {
    check::edits(&Php, TEMPLATES, 40);
}

#[test]
fn models_change_what_other_files_mean() {
    check::edits(&Php, LARAVEL, 40);
}

#[test]
fn files_that_nobody_can_read_change_what_other_files_mean() {
    let (one, two) = (endless("One"), endless("Other"));
    let known = "<?php\nnamespace App;\nclass One { function run(): One {} }\n";
    let files: Parts<'_> = &[
        ("One.php", &[&[&one, known, &two]]),
        ("Other.php", &[&[&one, known, "<?php\n"]]),
        (
            "use.php",
            &[
                &["<?php\nnamespace App;\n"],
                &["(new One)->run()->run(); new Other; f();\n"],
            ],
        ),
    ];
    check::edits(&Php, files, 8);
}

/// The first variant of every part.
fn project() -> Texts {
    let files = CLASSES
        .iter()
        .chain(LARAVEL)
        .chain(TEMPLATES)
        .chain(FUNCTIONS);
    let texts = files.map(|(path, parts)| {
        let text = parts.iter().map(|variants| variants[0]).collect::<String>();
        ((*path).to_owned(), text)
    });
    texts.collect()
}

#[test]
fn code_that_only_moves_changes_nothing_else() {
    check::moves(&Php, &project());
}

#[test]
fn an_unreadable_file_could_contain_anything() {
    // Nobody expects these to declare a name that another file has too: classes are looked for in
    // files with their names, and names for components in providers.
    let except = ["old/alias.php", "src/functions.php", "tests/Setup.php"];
    let mut project = project();
    check::unreadable_files(&Php, &project, &except);
    // Now Laravel comes from outside.
    project.remove("laravel/Model.php");
    let manifest = project
        .get_mut("composer.json")
        .expect("it is in FUNCTIONS");
    manifest.insert_str(1, r#""require": {"laravel/framework": "^12"}, "#);
    check::unreadable_files(&Php, &project, &except);
}

#[test]
fn broken_code_and_states_are_survived() {
    check::broken_code(&Php, &project(), 150);
    // Each damaged state means reading what PHP declares again, which takes long without
    // optimization.
    check::broken_states(&Php, &project(), 10);
}
