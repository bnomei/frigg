//! What names lead to in projects with Laravel.

mod support;

use support::expect;

const COMPOSER: (&str, &str) = (
    "composer.json",
    r#"{"require": {"laravel/framework": "^12.0"}, "autoload": {"psr-4": {"App\\": "app/", "Database\\Factories\\": "database/factories/"}}}"#,
);

const MODELS: (&str, &str) = (
    "app/Models/models.php",
    r"namespace App\Models;
use Illuminate\Database\Eloquent\{Builder, Collection, Model, SoftDeletes};
use Illuminate\Database\Eloquent\Attributes\{CollectedBy, Scope, UseEloquentBuilder};
use Illuminate\Database\Eloquent\Casts\Attribute;
use Illuminate\Database\Eloquent\Factories\HasFactory;
use Illuminate\Database\Eloquent\Relations\{BelongsTo, HasMany};
enum State: string { case Draft = 'a'; public function label(): string {} }
class Tag { public function run() {} }
class TagCast { public function get($model, $key, $value, $attributes): Tag {} }
class User extends \Illuminate\Foundation\Auth\User {
    use HasFactory;
    public function posts(): HasMany { return $this->hasMany(Post::class)->latest(); }
    public function getInitialsAttribute(): Tag {}
    protected function favoriteTag(): Attribute { return Attribute::get(fn () => new Tag); }
    public function title(): string {}
}
class Post extends Model {
    use HasFactory, SoftDeletes;
    protected $casts = ['state' => State::class];
    protected function casts(): array { return ['tag' => TagCast::class]; }
    public function author(): BelongsTo { return $this->belongsTo(User::class, 'user_id'); }
    public function comments() { return $this->hasMany(Comment::class); }
    public function scopePublished(Builder $query, Tag $tag) { $query->recent(); $tag->run(); } //= App/Models/Tag# App/Models/Post#recent(). App/Models/Tag#run().
    #[Scope] protected function recent($query) { $query->first()->publish(); } //= App/Models/Post#publish().
    public function publish(): static { return $this; }
}
#[UseEloquentBuilder(CommentBuilder::class), CollectedBy(CommentCollection::class)]
class Comment extends Model {
    public function post(): BelongsTo { return $this->belongsTo(Post::class); }
    public function hide() {}
}
/** @extends Builder<Comment> */
class CommentBuilder extends Builder {
    public function visible(): static { return $this->where(fn ($query) => $query->visible()); } //= App/Models/CommentBuilder#visible().
}
class CommentCollection extends Collection {
    public function hideAll() { $this->each(function (Comment $one) { $one->hide(); }); } //= App/Models/Comment# App/Models/Comment#hide().
}
",
);

const FACTORIES: (&str, &str) = (
    "database/factories/factories.php",
    r"namespace Database\Factories;
use Illuminate\Database\Eloquent\Factories\Factory;
class UserFactory extends Factory {
    public function admin(): static { return $this->state([])->afterCreating(fn ($user) => $user->posts()); } //= App/Models/User#posts().
}
class PostFactory extends Factory { public function published() { return $this->state([]); } }
",
);

#[test]
fn factories_belong_to_models() {
    expect(&[
        COMPOSER,
        MODELS,
        FACTORIES,
        (
            "tests/use.php",
            r"use App\Models\{Comment, Post, User};      //= App/Models/Comment# App/Models/Post# App/Models/User#
User::factory()->admin()->create()->posts();               //= App/Models/User# Database/Factories/UserFactory#admin(). App/Models/User#posts().
User::factory()->for(Post::factory()->published())->create(); //= App/Models/User# App/Models/Post# Database/Factories/PostFactory#published().
User::factory(3)->admin()->create()->first()->posts();     //= App/Models/User# Database/Factories/UserFactory#admin(). App/Models/User#posts().
User::factory()->count(3)->make()->each(fn ($one) => $one->posts()); //= App/Models/User# App/Models/User#posts().
User::factory()->times(2)->posts();                        //= App/Models/User# posts?
(new Database\Factories\PostFactory)->published()->createOne()->publish(); //= Database/Factories/PostFactory# Database/Factories/PostFactory#published(). App/Models/Post#publish().
Database\Factories\PostFactory::new()->create()->publish(); //= Database/Factories/PostFactory# App/Models/Post#publish().
Comment::factory()->create()->hide();                      //= App/Models/Comment# hide?
",
        ),
    ]);
}

#[test]
fn queries_relations_and_collections_know_their_model() {
    expect(&[
        COMPOSER,
        MODELS,
        (
            "app/use.php",
            r"use App\Models\{Comment, Post, Tag, User}; //= App/Models/Comment# App/Models/Post# App/Models/Tag# App/Models/User#
use Illuminate\Support\Facades\DB;                        //=
function f(User $user, Post $post) {                       //= App/Models/User# App/Models/Post#
    Post::where('id', 1)->first()->publish();              //= App/Models/Post# App/Models/Post#publish().
    Post::query()->with('x')->published(new Tag)->latest()->firstOrFail()->publish(); //= App/Models/Post# App/Models/Post#scopePublished(). App/Models/Tag# App/Models/Post#publish().
    Post::published(new Tag)->recent()->get()[0]->publish(); //= App/Models/Post# App/Models/Post#scopePublished(). App/Models/Tag# App/Models/Post#recent(). App/Models/Post#publish().
    Post::find(1)->publish(); Post::find([1])->first()->publish(); //= App/Models/Post# App/Models/Post#publish(). App/Models/Post# App/Models/Post#publish().
    Post::withTrashed()->whereTitle('x')->sole()->publish(); //= App/Models/Post# App/Models/Post#publish().
    Post::all()->filter(fn ($one) => $one->publish())->map(fn ($one) => $one->author)->first()->posts(); //= App/Models/Post# App/Models/Post#publish(). App/Models/Post#author(). App/Models/User#posts().
    Post::all()->each->publish(); Post::all()->map->author; //= App/Models/Post# App/Models/Post#publish(). App/Models/Post# App/Models/Post#author().
    foreach (Post::query()->paginate() as $one) { $one->publish(); } //= App/Models/Post# App/Models/Post#publish().
    $user->posts->first()->publish(); $user->posts()->create()->publish(); //= App/Models/User#posts(). App/Models/Post#publish(). App/Models/User#posts(). App/Models/Post#publish().
    $user->posts()->recent()->first()->author->posts;      //= App/Models/User#posts(). App/Models/Post#recent(). App/Models/Post#author(). App/Models/User#posts().
    $post->comments->hideAll(); $post->comments()->visible()->get()->hideAll(); //= App/Models/Post#comments(). App/Models/CommentCollection#hideAll(). App/Models/Post#comments(). App/Models/CommentBuilder#visible(). App/Models/CommentCollection#hideAll().
    Comment::visible()->first()->post->publish();          //= App/Models/Comment# App/Models/CommentBuilder#visible(). App/Models/Comment#post(). App/Models/Post#publish().
    $user->initials->run(); $user->favorite_tag->run(); $post->state->label(); $post->tag->run(); //= App/Models/User#getInitialsAttribute(). App/Models/Tag#run(). App/Models/User#favoriteTag(). App/Models/Tag#run(). App/Models/State#label(). App/Models/Tag#run().
    $user->title; $user->email; $user->fresh()->posts();   //= App/Models/User#posts().
    Post::query()->missing()->first();                     //= App/Models/Post#
    tap($post)->publish()->author; optional($post->author)->posts(); //= App/Models/Post#publish(). App/Models/Post#author(). App/Models/Post#author(). App/Models/User#posts().
    collect([1])->map(fn ($id): Post|User|null => $id)->map(fn (User $one) => $one->posts()); //= App/Models/Post# App/Models/User# App/Models/User# App/Models/User#posts().
    DB::table('posts')->first()->casts; $post->comments()->toBase()->get()->each(fn ($row) => $row->casts); //= App/Models/Post#comments().
    foreach (DB::connection('x')->select('y') as $row) { $row->casts; } $missing->casts; //= casts?
}
",
        ),
    ]);
}

#[test]
fn the_container_and_the_guard_give_objects() {
    expect(&[
        COMPOSER,
        MODELS,
        (
            "app/Service.php",
            r"namespace App;
class Service { public function run(): static {} }
class Clock extends \Illuminate\Support\Facades\Facade { protected static function getFacadeAccessor() { return Service::class; } } //= App/Service#
class Other extends \Illuminate\Support\Facades\Facade { protected static function getFacadeAccessor() { return 'x'; } }
",
        ),
        (
            "app/use.php",
            r"use App\{Clock, Service, Other}; use Illuminate\Support\Facades\Auth; //= App/Clock# App/Service# App/Other#
app(Service::class)->run(); resolve(Service::class)->run(); app()->make(Service::class)->run(); //= App/Service# App/Service#run(). App/Service# App/Service#run(). App/Service# App/Service#run().
Clock::run()->run(); Other::run();                         //= App/Clock# App/Service#run(). App/Service#run(). App/Other# run?
Auth::user()->posts(); auth()->user()->posts(); request()->user()->posts(); //= App/Models/User#posts(). App/Models/User#posts(). App/Models/User#posts().
",
        ),
        (
            "tests/ServiceTest.php",
            r"use App\Service;                                 //= App/Service#
class ServiceTest extends \Illuminate\Foundation\Testing\TestCase {
    function test() {
        $this->app->make(Service::class)->run();           //= App/Service# App/Service#run().
        $this->withoutExceptionHandling()->own();          //= ServiceTest#own().
        $this->mock(Service::class, fn ($mock) => $mock->run())->run(); //= App/Service# App/Service#run(). App/Service#run().
        $this->app->bind('x', fn ($app) => $app->make(Service::class)->run()); //= App/Service# App/Service#run().
    }
    function own() {}
}
",
        ),
    ]);
}

/// A model finds what belongs to it by name only if the project does not change how.
#[test]
fn a_project_can_say_what_belongs_to_a_model() {
    let project = |more: (&str, &str), wanted: &str| {
        let code = format!(
            "use App\\Models\\{{One, Two}}; //= App/Models/One# App/Models/Two#\n\
             One::factory()->mark(); Two::factory()->mark(); auth()->user()->run(); //= {wanted}\n"
        );
        let model = r"namespace App\Models; use Illuminate\Database\Eloquent\Factories\HasFactory;
class One extends \Illuminate\Database\Eloquent\Model { use HasFactory; }
class Two extends \Illuminate\Database\Eloquent\Model { /** @use HasFactory<\Database\Factories\OneFactory> */ use HasFactory; }
class User extends One { function run() {} }
class Person extends One { function run() {} }
";
        let factories = r"namespace Database\Factories; use Illuminate\Database\Eloquent\Factories\Factory;
class OneFactory extends Factory { function mark() {} }
class TwoFactory extends Factory { function mark() {} }
";
        expect(&[
            COMPOSER,
            ("app/Models/models.php", model),
            ("database/factories/factories.php", factories),
            more,
            ("use.php", &code),
        ]);
    };
    let one = "Database/Factories/OneFactory#mark().";
    project(
        ("a.php", ""),
        &format!("App/Models/One# {one} App/Models/Two# {one} App/Models/User#run()."),
    );
    project(
        (
            "config/auth.php",
            r"return ['providers' => ['users' => ['driver' => 'eloquent', 'model' => App\Models\Person::class]]];",
        ),
        &format!("App/Models/One# {one} App/Models/Two# {one} App/Models/Person#run()."),
    );
    project(
        (
            "app/Provider.php",
            r"\Illuminate\Database\Eloquent\Factories\Factory::guessFactoryNamesUsing(fn ($name) => 'X');",
        ),
        &format!("App/Models/One# mark? App/Models/Two# {one} App/Models/User#run()."),
    );
}

/// A parent that the repository does not have can only be a model if the class has relations.
#[test]
fn models_can_extend_a_class_of_a_package() {
    expect(&[
        COMPOSER,
        MODELS,
        (
            "app/use.php",
            r"use App\Models\User;                             //= App/Models/User#
class Team extends \Vendor\Team {
    public function owner(): \Illuminate\Database\Eloquent\Relations\BelongsTo { return $this->belongsTo(User::class); } //= App/Models/User#
}
class Page extends \Vendor\Page { public function owner() { return $this->belongsTo(User::class); } } //= App/Models/User#
function f(Team $team, Page $page) {                       //= Team# Page#
    $team->owner->posts(); Team::where('x', 1)->first()->owner(); //= Team#owner(). App/Models/User#posts(). Team# Team#owner().
    $page->owner->posts(); Page::where('x', 1)->first()->owner(); //= owner? posts? Page# owner?
}
",
        ),
    ]);
}

/// A text in the place of a closure is a column.
#[test]
fn columns_are_no_functions() {
    expect(&[
        COMPOSER,
        MODELS,
        (
            "app/use.php",
            r"function value() {} array_map('value', []); use App\Models\Post; //= value(). App/Models/Post#
Post::where('value', 1)->orWhere('value', 2)->get()->contains('value'); //= App/Models/Post#
",
        ),
    ]);
}

/// A name that no class declares can be a method of the project that Laravel calls.
#[test]
fn names_are_open_where_laravel_can_mean_a_method() {
    expect(&[
        COMPOSER,
        MODELS,
        (
            "app/helpers.php",
            "class Sheet { public $id; function getTotalProperty() {} function run() {} }",
        ),
        (
            "app/use.php",
            r"use App\Models\{Post, User}; use Illuminate\Database\Eloquent\{Builder, Model}; //= App/Models/Post# App/Models/User#
function f($some, Model $model, Builder $query, User $user) { //= App/Models/User#
    $some->posts; $some->comments; $some->initials; $some->favorite_tag; $some->favoriteTag; //= posts? comments? initials? favorite_tag? favoritetag?
    $some->total; $some->run; $some->missing;              //= total? run?
    $model->author; $model->id; $model->run; $model->save(); //= author? id?
    $query->published(); $query->recent(); $query->get();  //= published? recent?
    $user->run; $user->total_run;                          //=
    optional($some)->run(); optional($some)->total;        //= run? total?
}
",
        ),
        (
            "resources/views/a.blade.php",
            r"@foreach ($all as $one) {{ $loop->author }} {{ $one->author }} @endforeach {{--= author? --}}
",
        ),
    ]);
}

/// Laravel lets a project add methods to most of its classes.
#[test]
fn methods_that_the_project_adds_to_a_class_are_open() {
    expect(&[
        COMPOSER,
        MODELS,
        (
            "app/Providers/MacroServiceProvider.php",
            r"use Illuminate\Support\{Collection, Str}; use Vendor\Column;
Str::macro('initials', fn () => 1); $query->macro('recent', fn () => 1); Column::macro($name, fn () => 1);
Column::macro('money', fn () => 1); Collection::macro('first', fn () => 1); Column::other('plain', fn () => 1);
",
        ),
        (
            "app/use.php",
            r"use Illuminate\Support\Str; use Vendor\Column;
function f(Column $column, \Illuminate\Http\Request $request, \ArrayObject $list) {
    Str::initials(); Str::upper(); Column::make()->Money()->money; //= initials? money?
    $column->plain(); $column->other(); $column?->money(); $request->recent(); //= money? recent?
    collect([1])->first(); $list->count();
}
",
        ),
    ]);
}

/// Facades have names without a namespace. A project can give such a name to another class, and
/// `app('auth')` is about something else.
#[test]
fn facades_have_short_names() {
    expect(&[
        COMPOSER,
        MODELS,
        (
            "config/app.php",
            r"return ['aliases' => ['Date' => App\Models\Post::class]]; //= App/Models/Post#",
        ),
        (
            "resources/views/a.blade.php",
            "{{ Auth::user()->posts }} {{ app('auth')->posts }} {{ Date::find(1)->author }} \
             {{--= App/Models/User#posts(). posts? App/Models/Post# App/Models/Post#author(). --}}\n",
        ),
    ]);
    expect(&[
        (
            "src/DB.php",
            r"namespace Illuminate\Support\Facades; class DB { static function table() {} }",
        ),
        (
            "a.php",
            "use DB; DB::table(); \\Event::fake(); //= Illuminate/Support/Facades/DB# Illuminate/Support/Facades/DB# Illuminate/Support/Facades/DB#table().",
        ),
    ]);
}

/// In Laravel itself, only the code of `__call` says that a model has the methods of its queries.
#[test]
fn models_have_the_methods_of_their_queries_in_laravel_itself() {
    expect(&[(
        "src/Eloquent.php",
        r"namespace Illuminate\Database\Eloquent;
abstract class Model { function __call($method, $all) {} static function __callStatic($method, $all) {} }
/** @template T of Model */ class Builder {                //= Illuminate/Database/Eloquent/Model#
    function __call($method, $all) {} /** @return static */ function whereNot() {} /** @return T */ function first() {}
}
class Post extends Model { function publish() {} }         //= Illuminate/Database/Eloquent/Model#
Post::whereNot('a', 1)->whereTitle('b')->first()->publish(); //= Illuminate/Database/Eloquent/Post# Illuminate/Database/Eloquent/Builder#whereNot(). Illuminate/Database/Eloquent/Builder#first(). Illuminate/Database/Eloquent/Post#publish().
",
    )]);
}

/// Without Laravel, its names mean nothing. If the repository has it, its code is what counts.
#[test]
fn only_projects_with_laravel_know_it() {
    let code = r"class User extends \Illuminate\Database\Eloquent\Model { function run() {} }
User::find(1)->run();                                      //= User# User#run().
";
    let unknown = code.replace("User#run()", "run?").replace("run?.", "run?");
    expect(&[COMPOSER, ("a.php", code)]);
    expect(&[("composer.json", "{}"), ("a.php", &unknown)]);
    let own = code.replace(
        "User# User#run()",
        "User# Illuminate/Database/Eloquent/Model#find(). run?",
    );
    expect(&[
        COMPOSER,
        (
            "a.php",
            &own.replace("run?.", "run?").replace(
                "{ function",
                "{ //= Illuminate/Database/Eloquent/Model#\nfunction",
            ),
        ),
        (
            "src/Model.php",
            r"namespace Illuminate\Database\Eloquent; abstract class Model { static function find($id) {} }",
        ),
    ]);
}
