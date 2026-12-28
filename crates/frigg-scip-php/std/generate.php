<?php
// Writes `php.php`: what PHP itself declares, as its reflection tells it, with the types of
// `overlay.php` in place of those that PHP cannot write. Run it as `php generate.php > php.php`.
//
// Only what Frigg can use is kept: names, parents, which parameters are references or callables,
// and types that are arrays or objects.

$overlay = [];
$source = file_get_contents(__DIR__ . '/overlay.php');
preg_match_all('~(/\*\*(?:(?!\*/).)*\*/)\s*(?:abstract )?(class|interface|function)\s+([\w:]+)~s', $source, $found, PREG_SET_ORDER);
foreach ($found as [, $comment, $kind, $name]) {
    // Every tag needs its own line.
    $overlay[strtolower("$kind $name")] = preg_replace('~\s+(?=@)~', "\n* ", $comment);
}
$used = [];
function comment(string $key): string {
    global $overlay, $used;
    $used[strtolower($key)] = true;
    return isset($overlay[strtolower($key)]) ? $overlay[strtolower($key)] . "\n" : '';
}
// PHP has classes for its own tests, and every distribution has other extensions.
$extensions = ['Core', 'date', 'hash', 'json', 'pcre', 'random', 'Reflection', 'SPL', 'session', 'standard', 'mysqlnd',
    'libxml', 'openssl', 'zlib', 'PDO', 'bcmath', 'ctype', 'curl', 'dom', 'fileinfo', 'filter', 'ftp', 'gd', 'gettext', 'iconv',
    'intl', 'mbstring', 'pcntl', 'Phar', 'posix', 'readline', 'shmop', 'SimpleXML', 'sockets', 'sodium', 'sysvmsg', 'sysvsem',
    'sysvshm', 'tokenizer', 'xml', 'xmlreader', 'xmlwriter', 'xsl', 'zip', 'calendar', 'exif', 'FFI', 'sqlite3', 'mysqli', 'pdo_sqlite', 'soap', 'bz2', 'gmp', 'ldap', 'pgsql', 'tidy', 'dba', 'odbc', 'enchant', 'snmp', 'imap', 'apcu', 'redis', 'memcached', 'imagick', 'Zend OPcache'];
$is_kept = fn($what) => in_array($what->getExtensionName(), $extensions, true);

function type(?ReflectionType $type): string {
    return (string) $type;
}
function signature(ReflectionFunctionAbstract $function): string {
    $parameters = [];
    foreach ($function->getParameters() as $parameter) {
        $type = type($parameter->getType());
        // A type is needed only if it says what a closure gets, or what a reference becomes.
        $keep = $type !== '' && ($parameter->isPassedByReference() || str_contains($type, 'callable') || preg_match('~[A-Z]|array~', $type));
        $parameters[] = ($keep ? "$type " : '')
            . ($parameter->isPassedByReference() ? '&' : '')
            . ($parameter->isVariadic() ? '...' : '') . '$' . $parameter->getName();
    }
    $result = type($function->getReturnType() ?? $function->getTentativeReturnType());
    return '(' . implode(', ', $parameters) . ')' . ($result === '' ? '' : ": $result");
}
function header_of(ReflectionClass $class): string {
    $own = $class->getInterfaceNames();
    $parent = $class->getParentClass();
    $inherited = $parent ? $parent->getInterfaceNames() : [];
    foreach ($own as $interface) {
        $inherited = array_merge($inherited, (new ReflectionClass($interface))->getInterfaceNames());
    }
    // A comment can speak only about parents that are written out.
    $comment = $GLOBALS['overlay'][strtolower(($class->isInterface() ? 'interface ' : 'class ') . $class->getName())] ?? '';
    $own = array_filter($own, fn($name) => !in_array($name, $inherited, true) || str_contains($comment, "$name<"));
    sort($own);
    $kind = $class->isInterface() ? 'interface' : ($class->isEnum() ? 'enum' : 'class');
    $head = "$kind " . $class->getShortName();
    if ($parent) $head .= ' extends ' . '\\' . $parent->getName();
    if ($own && !$class->isEnum()) $head .= ($class->isInterface() ? ' extends ' : ' implements ') . implode(', ', array_map(fn($name) => "\\$name", $own));
    return $head;
}

$spaces = [];
$functions = get_defined_functions()['internal'];
sort($functions);
foreach ($functions as $name) {
    $function = new ReflectionFunction($name);
    // These two are statements to the parser.
    if (!$is_kept($function) || $name === 'exit' || $name === 'die') continue;
    $text = comment("function $name") . "function " . $function->getShortName() . signature($function) . ' {}';
    $spaces[$function->getNamespaceName()][] = $text;
}
$classes = array_merge(get_declared_classes(), get_declared_interfaces());
sort($classes);
foreach ($classes as $name) {
    $class = new ReflectionClass($name);
    if (!$class->isInternal() || !$is_kept($class)) continue;
    $body = [];
    $lines = [];
    foreach ($class->getReflectionConstants() as $constant) {
        if ($constant->getDeclaringClass()->getName() !== $class->getName()) continue;
        $lines[] = $class->isEnum() && $constant->isEnumCase() ? "case {$constant->getName()};" : "const {$constant->getName()} = 0;";
    }
    foreach ($class->getProperties() as $property) {
        if ($property->getDeclaringClass()->getName() !== $class->getName() || $property->isPrivate()) continue;
        $type = type($property->getType());
        $lines[] = comment("property $name::{$property->getName()}") . ($property->isStatic() ? 'static ' : 'public ') . ($type === '' ? '' : "$type ") . "\${$property->getName()};";
    }
    foreach ($class->getMethods() as $method) {
        if ($method->getDeclaringClass()->getName() !== $class->getName() || $method->isPrivate()) continue;
        $lines[] = comment("function $name::{$method->getName()}") . ($method->isStatic() ? 'static ' : '') . "function {$method->getName()}" . signature($method) . ';';
    }
    $spaces[$class->getNamespaceName()][] = comment("class $name") . comment("interface $name") . header_of($class) . " {\n" . implode("\n", $lines) . "\n}";
}
ksort($spaces);
echo "<?php\n// Made by generate.php with PHP " . PHP_VERSION . ".\n";
foreach ($spaces as $space => $lines) {
    echo "namespace $space {\n", implode("\n", $lines), "\n}\n";
}
foreach (array_diff_key($overlay, $used) as $key => $_) fwrite(STDERR, "not used: $key\n");
