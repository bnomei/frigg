<?php
// Compares `laravel.php` with an installation of Laravel, and prints what does not fit:
//
//     php check-laravel.php PROJECT
//
// PROJECT has a `vendor` directory with `laravel/framework`. Members that a release does not have
// yet are listed too, because older and newer releases differ.

if ($argc !== 2 || ! is_file("$argv[1]/vendor/autoload.php")) {
    exit("usage: php check-laravel.php PROJECT\n");
}
require "$argv[1]/vendor/autoload.php";

// The declarations get names of their own, so that both can be loaded. Each is loaded when another
// one needs it, whatever order they are in.
$source = file_get_contents(__DIR__.'/laravel.php');
$source = preg_replace('/\\\\Illuminate(?=\\\\)/', '\Ours$0', $source);
$source = str_replace('\Frigg\\', '\Ours\Frigg\\', $source);
$pieces = [];
foreach (preg_split('/^namespace /m', $source) as $block) {
    $space = rtrim('Ours\\'.trim(strstr($block, '{', true)), '\\');
    $comment = '(?:\/\*\*(?:(?!\*\/).)*\*\/\s*)?';
    $pattern = "/^$comment(?:abstract )?(class|interface|trait|function) (\w+)(?:[^{]*\{\}|.*?^\})\$/ms";
    preg_match_all($pattern, $block, $found, PREG_SET_ORDER);
    foreach ($found as [$text, $kind, $name]) {
        // The classes leave out much of what their interfaces ask for.
        $text = preg_replace('/^class /m', 'abstract class ', $text);
        $pieces["$space\\$name"] = "namespace $space; $text";
        $functions = [...$functions ?? [], ...$kind === 'function' ? ["$space\\$name"] : []];
    }
}
spl_autoload_register(function (string $name) use ($pieces): void {
    if (isset($pieces[$name])) {
        eval($pieces[$name]);
    } elseif (str_starts_with($name, 'Ours\\')) {
        // What `laravel.php` names but does not declare.
        $real = substr($name, strlen('Ours\\'));
        $kind = interface_exists($real) ? 'interface' : 'class';
        if ($kind === 'class' && ! class_exists($real)) {
            echo "$real: does not exist\n";
        }
        $at = strrpos($name, '\\');
        eval(sprintf('namespace %s; %s %s {}', substr($name, 0, $at), $kind, substr($name, $at + 1)));
    }
});

/** What a comment says after a tag. */
function tag(ReflectionFunctionAbstract $of, string $tag): string
{
    $pattern = "/^[\\s*\\/]*@$tag\\s+((?:\\((?:[^()]|(?1))*\\)|<(?:[^<>]|(?1))*>|[^\\s(<])+)/m";
    preg_match($pattern, (string) $of->getDocComment(), $found);

    return $found[1] ?? '';
}

/** Whether a type is the object itself, or `$this|T`, where a callback gives the other one. */
function is_itself(string $type): bool
{
    return preg_match('/^(static|\$this|self)\b(?!\|mixed)/', $type) === 1;
}

/** A method of a class, or of what it hands calls on to. */
function method_of(ReflectionClass $class, string $name): ?ReflectionMethod
{
    if ($class->hasMethod($name)) {
        return $class->getMethod($name);
    }
    $behind = [
        \Illuminate\Database\Eloquent\Builder::class => \Illuminate\Database\Query\Builder::class,
        \Illuminate\Database\Eloquent\Relations\Relation::class => \Illuminate\Database\Eloquent\Builder::class,
    ];
    foreach ($behind as $from => $to) {
        if (is_a($class->name, $from, true)) {
            return method_of(new ReflectionClass($to), $name);
        }
    }

    return null;
}

function compare(string $name, ReflectionFunctionAbstract $ours, ReflectionFunctionAbstract $real): void
{
    $names = fn ($of) => array_map(fn ($parameter) => $parameter->name, $of->getParameters());
    $known = $names($real);
    foreach ($names($ours) as $at => $parameter) {
        if (($known[$at] ?? null) !== $parameter) {
            echo "$name: parameter $at is $parameter, but \$", $known[$at] ?? 'nothing', " there\n";
        }
    }
    if ($ours instanceof ReflectionMethod && $ours->isStatic() !== $real->isStatic()) {
        echo "$name: is static in one of them only\n";
    }
    if ($ours instanceof ReflectionMethod && $ours->isProtected() !== $real->isProtected()) {
        echo "$name: is protected in one of them only\n";
    }
    $gives = fn ($of) => tag($of, 'return') ?: (string) $of->getReturnType();
    [$ours_gives, $real_gives] = [$gives($ours), $gives($real)];
    $is_same = is_itself($ours_gives) === is_itself($real_gives);
    // Types of our own say more than Laravel does.
    $is_exact = str_contains($ours_gives, 'laravel-') || $real_gives === '';
    if (! $is_same && ! $is_exact || getenv('ALL')) {
        echo "$name: gives $ours_gives, but $real_gives there\n";
    }
}

foreach (array_keys($pieces) as $class) {
    $name = substr($class, strlen('Ours\\'));
    if (in_array($class, $functions)) {
        eval($pieces[$class]);
        match (function_exists($name)) {
            true => compare("$name()", new ReflectionFunction($class), new ReflectionFunction($name)),
            false => print("$name(): does not exist\n"),
        };
        continue;
    }
    if (str_starts_with($name, 'Frigg\\')) {
        continue;
    }
    $ours = new ReflectionClass($class);
    if (! class_exists($name) && ! interface_exists($name) && ! trait_exists($name)) {
        echo "$name: does not exist\n";
        continue;
    }
    $real = new ReflectionClass($name);
    $parent = $ours->getParentClass();
    if ($parent && ! $real->isSubclassOf(preg_replace('/^Ours\\\\/', '', $parent->name))) {
        echo "$name: does not extend $parent->name\n";
    }
    foreach ($ours->getInterfaceNames() as $interface) {
        if (! $real->implementsInterface(preg_replace('/^Ours\\\\/', '', $interface))) {
            echo "$name: does not implement $interface\n";
        }
    }
    foreach ($ours->getMethods() as $method) {
        if ($method->class !== $class) {
            continue;
        }
        if ($known = method_of($real, $method->name)) {
            compare("$name::$method->name()", $method, $known);
        } elseif (! preg_match("/\\b$method->name\\(/", (string) $real->getDocComment())) {
            echo "$name::$method->name(): does not exist\n";
        }
    }
    foreach ($ours->getProperties() as $property) {
        if ($property->class === $class && ! $real->hasProperty($property->name)) {
            echo "$name::\$$property->name: does not exist\n";
        }
    }
}

$pattern = "/^class_alias\\(\\\\([\\w\\\\]+)::class, '(\\w+)'\\);$/m";
preg_match_all($pattern, file_get_contents(__DIR__.'/laravel.php'), $found);
$ours = array_combine($found[2], $found[1]);
$real = Illuminate\Support\Facades\Facade::defaultAliases()->all();
foreach (array_keys($ours + $real) as $alias) {
    if (($ours[$alias] ?? null) !== ($real[$alias] ?? null)) {
        echo "$alias: is ", $ours[$alias] ?? 'missing', ', but ', $real[$alias] ?? 'nothing', " there\n";
    }
}
