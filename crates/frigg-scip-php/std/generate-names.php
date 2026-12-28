<?php
// Writes `names.txt`: the public methods of Laravel and Carbon, one name on each line. Run it as
// `php generate-names.php PROJECT > names.txt`.
//
// PROJECT has a `vendor` directory with `laravel/framework`.

$names = [];
foreach (['laravel/framework/src', 'nesbot/carbon/src'] as $package) {
    $files = new RecursiveIteratorIterator(new RecursiveDirectoryIterator("$argv[1]/vendor/$package"));
    foreach (new RegexIterator($files, '/\.php$/') as $file) {
        $source = file_get_contents($file);
        $names[] = preg_match_all('/@method +(?:static +)?[^\s(]+ +(\w+)\(/', $source, $found) ? $found[1] : [];
        $tokens = array_filter(PhpToken::tokenize($source), fn ($token) => ! $token->isIgnorable());
        $tokens = array_values($tokens);
        foreach ($tokens as $at => $token) {
            if (! $token->is(T_FUNCTION) || ! isset($tokens[$at + 1]) || ! $tokens[$at + 1]->is(T_STRING)) {
                continue;
            }
            $before = array_slice($tokens, max(0, $at - 3), min(3, $at));
            $is_hidden = array_filter($before, fn ($token) => $token->is([T_PRIVATE, T_PROTECTED]));
            $names[] = $is_hidden ? [] : [$tokens[$at + 1]->text];
        }
    }
}
$names = array_unique(array_merge(...$names));
sort($names, SORT_STRING);
echo implode("\n", $names), "\n";
