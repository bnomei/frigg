<?php
// Made by generate.php with PHP 8.4.29.
namespace  {
function _($message): string {}
function abs($num): int|float {}
function acos($num): float {}
function acosh($num): float {}
function addcslashes($string, $characters): string {}
function addslashes($string): string {}
function array_all(array $array, callable $callback): bool {}
function array_any(array $array, callable $callback): bool {}
function array_change_key_case(array $array, $case): array {}
/**
* @template T
* @param array<T> $array
* @return list<array<T>> */
function array_chunk(array $array, $length, $preserve_keys): array {}
function array_column(array $array, $column_key, $index_key): array {}
/**
* @template K
* @template T
* @param array<K> $keys
* @param array<T> $values
* @return array<K, T> */
function array_combine(array $keys, array $values): array {}
function array_count_values(array $array): array {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @return array<K, T> */
function array_diff(array $array, array ...$arrays): array {}
function array_diff_assoc(array $array, array ...$arrays): array {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @return array<K, T> */
function array_diff_key(array $array, array ...$arrays): array {}
function array_diff_uassoc(array $array, ...$rest): array {}
function array_diff_ukey(array $array, ...$rest): array {}
/**
* @template T
* @param T $value
* @return array<int, T> */
function array_fill($start_index, $count, $value): array {}
/**
* @template K
* @template T
* @param array<K> $keys
* @param T $value
* @return array<K, T> */
function array_fill_keys(array $keys, $value): array {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @param callable(T, mixed): bool $callback
* @return array<K, T> */
function array_filter(array $array, ?callable $callback, $mode): array {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @param callable(T, K): bool $callback
* @return T|null */
function array_find(array $array, callable $callback): mixed {}
function array_find_key(array $array, callable $callback): mixed {}
function array_flip(array $array): array {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @return array<K, T> */
function array_intersect(array $array, array ...$arrays): array {}
function array_intersect_assoc(array $array, array ...$arrays): array {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @return array<K, T> */
function array_intersect_key(array $array, array ...$arrays): array {}
function array_intersect_uassoc(array $array, ...$rest): array {}
function array_intersect_ukey(array $array, ...$rest): array {}
function array_is_list(array $array): bool {}
function array_key_exists($key, array $array): bool {}
function array_key_first(array $array): string|int|null {}
function array_key_last(array $array): string|int|null {}
/**
* @template K
* @param array<K, mixed> $array
* @return list<K> */
function array_keys(array $array, $filter_value, $strict): array {}
/**
* @template K
* @template T
* @template R
* @param callable(T, mixed): R $callback
* @param array<K, T> $array
* @return array<K, R> */
function array_map(?callable $callback, array $array, array ...$arrays): array {}
/**
* @template K
* @template T
* @param array<K, T> ...$arrays
* @return array<K, T> */
function array_merge(array ...$arrays): array {}
function array_merge_recursive(array ...$arrays): array {}
function array_multisort(&$array, &...$rest): bool {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @param T $value
* @return array<K, T> */
function array_pad(array $array, $length, $value): array {}
/**
* @template T
* @param array<T> $array
* @return T|null */
function array_pop(array &$array): mixed {}
function array_product(array $array): int|float {}
function array_push(array &$array, ...$values): int {}
function array_rand(array $array, $num): array|string|int {}
/**
* @template T
* @template R
* @param array<T> $array
* @param callable(R, T): R $callback
* @param R $initial
* @return R */
function array_reduce(array $array, callable $callback, $initial): mixed {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @param array<K, T> ...$replacements
* @return array<K, T> */
function array_replace(array $array, array ...$replacements): array {}
function array_replace_recursive(array $array, array ...$replacements): array {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @return array<K, T> */
function array_reverse(array $array, $preserve_keys): array {}
function array_search($needle, array $haystack, $strict): string|int|false {}
/**
* @template T
* @param array<T> $array
* @return T|null */
function array_shift(array &$array): mixed {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @return array<K, T> */
function array_slice(array $array, $offset, $length, $preserve_keys): array {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @return array<K, T> */
function array_splice(array &$array, $offset, $length, $replacement): array {}
function array_sum(array $array): int|float {}
function array_udiff(array $array, ...$rest): array {}
function array_udiff_assoc(array $array, ...$rest): array {}
function array_udiff_uassoc(array $array, ...$rest): array {}
function array_uintersect(array $array, ...$rest): array {}
function array_uintersect_assoc(array $array, ...$rest): array {}
function array_uintersect_uassoc(array $array, ...$rest): array {}
/**
* @template K
* @template T
* @param array<K, T> $array
* @return array<K, T> */
function array_unique(array $array, $flags): array {}
function array_unshift(array &$array, ...$values): int {}
/**
* @template T
* @param array<T> $array
* @return list<T> */
function array_values(array $array): array {}
/**
* @template T
* @param array<T> $array
* @param callable(T, mixed) $callback */
function array_walk(object|array &$array, callable $callback, $arg): true {}
function array_walk_recursive(object|array &$array, callable $callback, $arg): true {}
function arsort(array &$array, $flags): true {}
function asin($num): float {}
function asinh($num): float {}
function asort(array &$array, $flags): true {}
function assert($assertion, Throwable|string|null $description): bool {}
function assert_options($option, $value): mixed {}
function atan($num): float {}
function atan2($y, $x): float {}
function atanh($num): float {}
function base64_decode($string, $strict): string|false {}
function base64_encode($string): string {}
function base_convert($num, $from_base, $to_base): string {}
function basename($path, $suffix): string {}
function bcadd($num1, $num2, $scale): string {}
function bcceil($num): string {}
function bccomp($num1, $num2, $scale): int {}
function bcdiv($num1, $num2, $scale): string {}
function bcdivmod($num1, $num2, $scale): array {}
function bcfloor($num): string {}
function bcmod($num1, $num2, $scale): string {}
function bcmul($num1, $num2, $scale): string {}
function bcpow($num, $exponent, $scale): string {}
function bcpowmod($num, $exponent, $modulus, $scale): string {}
function bcround($num, $precision, RoundingMode $mode): string {}
function bcscale($scale): int {}
function bcsqrt($num, $scale): string {}
function bcsub($num1, $num2, $scale): string {}
function bin2hex($string): string {}
function bind_textdomain_codeset($domain, $codeset): string|false {}
function bindec($binary_string): int|float {}
function bindtextdomain($domain, $directory): string|false {}
function boolval($value): bool {}
function cal_days_in_month($calendar, $month, $year): int {}
function cal_from_jd($julian_day, $calendar): array {}
function cal_info($calendar): array {}
function cal_to_jd($calendar, $month, $day, $year): int {}
/**
* @template R
* @param callable(): R $callback
* @return R */
function call_user_func(callable $callback, ...$args): mixed {}
/**
* @template R
* @param callable(): R $callback
* @return R */
function call_user_func_array(callable $callback, array $args): mixed {}
function ceil($num): float {}
function chdir($directory): bool {}
function checkdate($month, $day, $year): bool {}
function checkdnsrr($hostname, $type): bool {}
function chgrp($filename, $group): bool {}
function chmod($filename, $permissions): bool {}
function chop($string, $characters): string {}
function chown($filename, $user): bool {}
function chr($codepoint): string {}
function chroot($directory): bool {}
function chunk_split($string, $length, $separator): string {}
function class_alias($class, $alias, $autoload): bool {}
function class_exists($class, $autoload): bool {}
function class_implements($object_or_class, $autoload): array|false {}
function class_parents($object_or_class, $autoload): array|false {}
function class_uses($object_or_class, $autoload): array|false {}
function clearstatcache($clear_realpath_cache, $filename): void {}
function cli_get_process_title(): ?string {}
function cli_set_process_title($title): bool {}
function closedir($dir_handle): void {}
function closelog(): true {}
function collator_asort(Collator $object, array &$array, $flags): bool {}
function collator_compare(Collator $object, $string1, $string2): int|false {}
function collator_create($locale): ?Collator {}
function collator_get_attribute(Collator $object, $attribute): int|false {}
function collator_get_error_code(Collator $object): int|false {}
function collator_get_error_message(Collator $object): string|false {}
function collator_get_locale(Collator $object, $type): string|false {}
function collator_get_sort_key(Collator $object, $string): string|false {}
function collator_get_strength(Collator $object): int {}
function collator_set_attribute(Collator $object, $attribute, $value): bool {}
function collator_set_strength(Collator $object, $strength): true {}
function collator_sort(Collator $object, array &$array, $flags): bool {}
function collator_sort_with_sort_keys(Collator $object, array &$array): bool {}
function compact($var_name, ...$var_names): array {}
function connection_aborted(): int {}
function connection_status(): int {}
function constant($name): mixed {}
function convert_uudecode($string): string|false {}
function convert_uuencode($string): string {}
function copy($from, $to, $context): bool {}
function cos($num): float {}
function cosh($num): float {}
function count(Countable|array $value, $mode): int {}
function count_chars($string, $mode): array|string {}
function crc32($string): int {}
function crypt($string, $salt): string {}
function ctype_alnum($text): bool {}
function ctype_alpha($text): bool {}
function ctype_cntrl($text): bool {}
function ctype_digit($text): bool {}
function ctype_graph($text): bool {}
function ctype_lower($text): bool {}
function ctype_print($text): bool {}
function ctype_punct($text): bool {}
function ctype_space($text): bool {}
function ctype_upper($text): bool {}
function ctype_xdigit($text): bool {}
function curl_close(CurlHandle $handle): void {}
function curl_copy_handle(CurlHandle $handle): CurlHandle|false {}
function curl_errno(CurlHandle $handle): int {}
function curl_error(CurlHandle $handle): string {}
function curl_escape(CurlHandle $handle, $string): string|false {}
function curl_exec(CurlHandle $handle): string|bool {}
function curl_file_create($filename, $mime_type, $posted_filename): CURLFile {}
function curl_getinfo(CurlHandle $handle, $option): mixed {}
function curl_init($url): CurlHandle|false {}
function curl_multi_add_handle(CurlMultiHandle $multi_handle, CurlHandle $handle): int {}
function curl_multi_close(CurlMultiHandle $multi_handle): void {}
function curl_multi_errno(CurlMultiHandle $multi_handle): int {}
function curl_multi_exec(CurlMultiHandle $multi_handle, &$still_running): int {}
function curl_multi_getcontent(CurlHandle $handle): ?string {}
function curl_multi_info_read(CurlMultiHandle $multi_handle, &$queued_messages): array|false {}
function curl_multi_init(): CurlMultiHandle {}
function curl_multi_remove_handle(CurlMultiHandle $multi_handle, CurlHandle $handle): int {}
function curl_multi_select(CurlMultiHandle $multi_handle, $timeout): int {}
function curl_multi_setopt(CurlMultiHandle $multi_handle, $option, $value): bool {}
function curl_multi_strerror($error_code): ?string {}
function curl_pause(CurlHandle $handle, $flags): int {}
function curl_reset(CurlHandle $handle): void {}
function curl_setopt(CurlHandle $handle, $option, $value): bool {}
function curl_setopt_array(CurlHandle $handle, array $options): bool {}
function curl_share_close(CurlShareHandle $share_handle): void {}
function curl_share_errno(CurlShareHandle $share_handle): int {}
function curl_share_init(): CurlShareHandle {}
function curl_share_setopt(CurlShareHandle $share_handle, $option, $value): bool {}
function curl_share_strerror($error_code): ?string {}
function curl_strerror($error_code): ?string {}
function curl_unescape(CurlHandle $handle, $string): string|false {}
function curl_upkeep(CurlHandle $handle): bool {}
function curl_version(): array|false {}
/**
* @template T
* @param array<T> $array
* @return T|false */
function current(object|array $array): mixed {}
function date($format, $timestamp): string {}
function date_add(DateTime $object, DateInterval $interval): DateTime {}
function date_create($datetime, ?DateTimeZone $timezone): DateTime|false {}
function date_create_from_format($format, $datetime, ?DateTimeZone $timezone): DateTime|false {}
function date_create_immutable($datetime, ?DateTimeZone $timezone): DateTimeImmutable|false {}
function date_create_immutable_from_format($format, $datetime, ?DateTimeZone $timezone): DateTimeImmutable|false {}
function date_date_set(DateTime $object, $year, $month, $day): DateTime {}
function date_default_timezone_get(): string {}
function date_default_timezone_set($timezoneId): bool {}
function date_diff(DateTimeInterface $baseObject, DateTimeInterface $targetObject, $absolute): DateInterval {}
function date_format(DateTimeInterface $object, $format): string {}
function date_get_last_errors(): array|false {}
function date_interval_create_from_date_string($datetime): DateInterval|false {}
function date_interval_format(DateInterval $object, $format): string {}
function date_isodate_set(DateTime $object, $year, $week, $dayOfWeek): DateTime {}
function date_modify(DateTime $object, $modifier): DateTime|false {}
function date_offset_get(DateTimeInterface $object): int {}
function date_parse($datetime): array {}
function date_parse_from_format($format, $datetime): array {}
function date_sub(DateTime $object, DateInterval $interval): DateTime {}
function date_sun_info($timestamp, $latitude, $longitude): array {}
function date_sunrise($timestamp, $returnFormat, $latitude, $longitude, $zenith, $utcOffset): string|int|float|false {}
function date_sunset($timestamp, $returnFormat, $latitude, $longitude, $zenith, $utcOffset): string|int|float|false {}
function date_time_set(DateTime $object, $hour, $minute, $second, $microsecond): DateTime {}
function date_timestamp_get(DateTimeInterface $object): int {}
function date_timestamp_set(DateTime $object, $timestamp): DateTime {}
function date_timezone_get(DateTimeInterface $object): DateTimeZone|false {}
function date_timezone_set(DateTime $object, DateTimeZone $timezone): DateTime {}
function datefmt_create($locale, $dateType, $timeType, $timezone, IntlCalendar|int|null $calendar, $pattern): ?IntlDateFormatter {}
function datefmt_format(IntlDateFormatter $formatter, $datetime): string|false {}
function datefmt_format_object($datetime, $format, $locale): string|false {}
function datefmt_get_calendar(IntlDateFormatter $formatter): int|false {}
function datefmt_get_calendar_object(IntlDateFormatter $formatter): IntlCalendar|false|null {}
function datefmt_get_datetype(IntlDateFormatter $formatter): int|false {}
function datefmt_get_error_code(IntlDateFormatter $formatter): int {}
function datefmt_get_error_message(IntlDateFormatter $formatter): string {}
function datefmt_get_locale(IntlDateFormatter $formatter, $type): string|false {}
function datefmt_get_pattern(IntlDateFormatter $formatter): string|false {}
function datefmt_get_timetype(IntlDateFormatter $formatter): int|false {}
function datefmt_get_timezone(IntlDateFormatter $formatter): IntlTimeZone|false {}
function datefmt_get_timezone_id(IntlDateFormatter $formatter): string|false {}
function datefmt_is_lenient(IntlDateFormatter $formatter): bool {}
function datefmt_localtime(IntlDateFormatter $formatter, $string, &$offset): array|false {}
function datefmt_parse(IntlDateFormatter $formatter, $string, &$offset): int|float|false {}
function datefmt_set_calendar(IntlDateFormatter $formatter, IntlCalendar|int|null $calendar): bool {}
function datefmt_set_lenient(IntlDateFormatter $formatter, $lenient): void {}
function datefmt_set_pattern(IntlDateFormatter $formatter, $pattern): bool {}
function datefmt_set_timezone(IntlDateFormatter $formatter, $timezone): bool {}
function dcgettext($domain, $message, $category): string {}
function dcngettext($domain, $singular, $plural, $count, $category): string {}
function debug_backtrace($options, $limit): array {}
function debug_print_backtrace($options, $limit): void {}
function debug_zval_dump($value, ...$values): void {}
function decbin($num): string {}
function dechex($num): string {}
function decoct($num): string {}
function define($constant_name, $value, $case_insensitive): bool {}
function defined($constant_name): bool {}
function deflate_add(DeflateContext $context, $data, $flush_mode): string|false {}
function deflate_init($encoding, object|array $options): DeflateContext|false {}
function deg2rad($num): float {}
function dgettext($domain, $message): string {}
function dir($directory, $context): Directory|false {}
function dirname($path, $levels): string {}
function disk_free_space($directory): float|false {}
function disk_total_space($directory): float|false {}
function diskfreespace($directory): float|false {}
function dl($extension_filename): bool {}
function dngettext($domain, $singular, $plural, $count): string {}
function dns_check_record($hostname, $type): bool {}
function dns_get_mx($hostname, &$hosts, &$weights): bool {}
function dns_get_record($hostname, $type, &$authoritative_name_servers, &$additional_records, $raw): array|false {}
function dom_import_simplexml($node): DOMAttr|DOMElement {}
function doubleval($value): float {}
function easter_date($year, $mode): int {}
function easter_days($year, $mode): int {}
/**
* @template T
* @param array<T> $array
* @return T|false */
function end(object|array &$array): mixed {}
function enum_exists($enum, $autoload): bool {}
function error_clear_last(): void {}
function error_get_last(): ?array {}
function error_log($message, $message_type, $destination, $additional_headers): bool {}
function error_reporting($error_level): int {}
function escapeshellarg($arg): string {}
function escapeshellcmd($command): string {}
function exec($command, &$output, &$result_code): string|false {}
function exif_imagetype($filename): int|false {}
function exif_read_data($file, $required_sections, $as_arrays, $read_thumbnail): array|false {}
function exif_tagname($index): string|false {}
function exif_thumbnail($file, &$width, &$height, &$image_type): string|false {}
function exp($num): float {}
function explode($separator, $string, $limit): array {}
function expm1($num): float {}
function extension_loaded($extension): bool {}
function extract(array &$array, $flags, $prefix): int {}
function fclose($stream): bool {}
function fdatasync($stream): bool {}
function fdiv($num1, $num2): float {}
function feof($stream): bool {}
function fflush($stream): bool {}
function fgetc($stream): string|false {}
function fgetcsv($stream, $length, $separator, $enclosure, $escape): array|false {}
function fgets($stream, $length): string|false {}
function file($filename, $flags, $context): array|false {}
function file_exists($filename): bool {}
function file_get_contents($filename, $use_include_path, $context, $offset, $length): string|false {}
function file_put_contents($filename, $data, $flags, $context): int|false {}
function fileatime($filename): int|false {}
function filectime($filename): int|false {}
function filegroup($filename): int|false {}
function fileinode($filename): int|false {}
function filemtime($filename): int|false {}
function fileowner($filename): int|false {}
function fileperms($filename): int|false {}
function filesize($filename): int|false {}
function filetype($filename): string|false {}
function filter_has_var($input_type, $var_name): bool {}
function filter_id($name): int|false {}
function filter_input($type, $var_name, $filter, array|int $options): mixed {}
function filter_input_array($type, array|int $options, $add_empty): array|false|null {}
function filter_list(): array {}
function filter_var($value, $filter, array|int $options): mixed {}
function filter_var_array(array $array, array|int $options, $add_empty): array|false|null {}
function finfo_buffer($finfo, $string, $flags, $context): string|false {}
function finfo_close($finfo): bool {}
function finfo_file($finfo, $filename, $flags, $context): string|false {}
function finfo_open($flags, $magic_database): finfo|false {}
function finfo_set_flags($finfo, $flags): true {}
function floatval($value): float {}
function flock($stream, $operation, &$would_block): bool {}
function floor($num): float {}
function flush(): void {}
function fmod($num1, $num2): float {}
function fnmatch($pattern, $filename, $flags): bool {}
function fopen($filename, $mode, $use_include_path, $context) {}
function forward_static_call(callable $callback, ...$args): mixed {}
function forward_static_call_array(callable $callback, array $args): mixed {}
function fpassthru($stream): int {}
function fpow($num, $exponent): float {}
function fprintf($stream, $format, ...$values): int {}
function fputcsv($stream, array $fields, $separator, $enclosure, $escape, $eol): int|false {}
function fputs($stream, $data, $length): int|false {}
function fread($stream, $length): string|false {}
function frenchtojd($month, $day, $year): int {}
function fscanf($stream, $format, mixed &...$vars): array|int|false|null {}
function fseek($stream, $offset, $whence): int {}
function fsockopen($hostname, $port, &$error_code, &$error_message, $timeout) {}
function fstat($stream): array|false {}
function fsync($stream): bool {}
function ftell($stream): int|false {}
function ftok($filename, $project_id): int {}
function ftp_alloc(FTP\Connection $ftp, $size, &$response): bool {}
function ftp_append(FTP\Connection $ftp, $remote_filename, $local_filename, $mode): bool {}
function ftp_cdup(FTP\Connection $ftp): bool {}
function ftp_chdir(FTP\Connection $ftp, $directory): bool {}
function ftp_chmod(FTP\Connection $ftp, $permissions, $filename): int|false {}
function ftp_close(FTP\Connection $ftp): bool {}
function ftp_connect($hostname, $port, $timeout): FTP\Connection|false {}
function ftp_delete(FTP\Connection $ftp, $filename): bool {}
function ftp_exec(FTP\Connection $ftp, $command): bool {}
function ftp_fget(FTP\Connection $ftp, $stream, $remote_filename, $mode, $offset): bool {}
function ftp_fput(FTP\Connection $ftp, $remote_filename, $stream, $mode, $offset): bool {}
function ftp_get(FTP\Connection $ftp, $local_filename, $remote_filename, $mode, $offset): bool {}
function ftp_get_option(FTP\Connection $ftp, $option): int|bool {}
function ftp_login(FTP\Connection $ftp, $username, $password): bool {}
function ftp_mdtm(FTP\Connection $ftp, $filename): int {}
function ftp_mkdir(FTP\Connection $ftp, $directory): string|false {}
function ftp_mlsd(FTP\Connection $ftp, $directory): array|false {}
function ftp_nb_continue(FTP\Connection $ftp): int {}
function ftp_nb_fget(FTP\Connection $ftp, $stream, $remote_filename, $mode, $offset): int {}
function ftp_nb_fput(FTP\Connection $ftp, $remote_filename, $stream, $mode, $offset): int {}
function ftp_nb_get(FTP\Connection $ftp, $local_filename, $remote_filename, $mode, $offset): int|false {}
function ftp_nb_put(FTP\Connection $ftp, $remote_filename, $local_filename, $mode, $offset): int|false {}
function ftp_nlist(FTP\Connection $ftp, $directory): array|false {}
function ftp_pasv(FTP\Connection $ftp, $enable): bool {}
function ftp_put(FTP\Connection $ftp, $remote_filename, $local_filename, $mode, $offset): bool {}
function ftp_pwd(FTP\Connection $ftp): string|false {}
function ftp_quit(FTP\Connection $ftp): bool {}
function ftp_raw(FTP\Connection $ftp, $command): ?array {}
function ftp_rawlist(FTP\Connection $ftp, $directory, $recursive): array|false {}
function ftp_rename(FTP\Connection $ftp, $from, $to): bool {}
function ftp_rmdir(FTP\Connection $ftp, $directory): bool {}
function ftp_set_option(FTP\Connection $ftp, $option, $value): bool {}
function ftp_site(FTP\Connection $ftp, $command): bool {}
function ftp_size(FTP\Connection $ftp, $filename): int {}
function ftp_ssl_connect($hostname, $port, $timeout): FTP\Connection|false {}
function ftp_systype(FTP\Connection $ftp): string|false {}
function ftruncate($stream, $size): bool {}
function func_get_arg($position): mixed {}
function func_get_args(): array {}
function func_num_args(): int {}
function function_exists($function): bool {}
function fwrite($stream, $data, $length): int|false {}
function gc_collect_cycles(): int {}
function gc_disable(): void {}
function gc_enable(): void {}
function gc_enabled(): bool {}
function gc_mem_caches(): int {}
function gc_status(): array {}
function gd_info(): array {}
function get_browser($user_agent, $return_array): object|array|false {}
function get_called_class(): string {}
function get_cfg_var($option): array|string|false {}
function get_class($object): string {}
function get_class_methods($object_or_class): array {}
function get_class_vars($class): array {}
function get_current_user(): string {}
function get_debug_type($value): string {}
function get_declared_classes(): array {}
function get_declared_interfaces(): array {}
function get_declared_traits(): array {}
function get_defined_constants($categorize): array {}
function get_defined_functions($exclude_disabled): array {}
function get_defined_vars(): array {}
function get_extension_funcs($extension): array|false {}
function get_headers($url, $associative, $context): array|false {}
function get_html_translation_table($table, $flags, $encoding): array {}
function get_include_path(): string|false {}
function get_included_files(): array {}
function get_loaded_extensions($zend_extensions): array {}
function get_mangled_object_vars($object): array {}
function get_meta_tags($filename, $use_include_path): array|false {}
function get_object_vars($object): array {}
function get_parent_class($object_or_class): string|false {}
function get_required_files(): array {}
function get_resource_id($resource): int {}
function get_resource_type($resource): string {}
function get_resources($type): array {}
function getcwd(): string|false {}
function getdate($timestamp): array {}
function getenv($name, $local_only): array|string|false {}
function gethostbyaddr($ip): string|false {}
function gethostbyname($hostname): string {}
function gethostbynamel($hostname): array|false {}
function gethostname(): string|false {}
function getimagesize($filename, &$image_info): array|false {}
function getimagesizefromstring($string, &$image_info): array|false {}
function getlastmod(): int|false {}
function getmxrr($hostname, &$hosts, &$weights): bool {}
function getmygid(): int|false {}
function getmyinode(): int|false {}
function getmypid(): int|false {}
function getmyuid(): int|false {}
function getopt($short_options, array $long_options, &$rest_index): array|false {}
function getprotobyname($protocol): int|false {}
function getprotobynumber($protocol): string|false {}
function getrandmax(): int {}
function getrusage($mode): array|false {}
function getservbyname($service, $protocol): int|false {}
function getservbyport($port, $protocol): string|false {}
function gettext($message): string {}
function gettimeofday($as_float): array|float {}
function gettype($value): string {}
function glob($pattern, $flags): array|false {}
function gmdate($format, $timestamp): string {}
function gmmktime($hour, $minute, $second, $month, $day, $year): int|false {}
function gmstrftime($format, $timestamp): string|false {}
function grapheme_extract($haystack, $size, $type, $offset, &$next): string|false {}
function grapheme_str_split($string, $length): array|false {}
function grapheme_stripos($haystack, $needle, $offset): int|false {}
function grapheme_stristr($haystack, $needle, $beforeNeedle): string|false {}
function grapheme_strlen($string): int|false|null {}
function grapheme_strpos($haystack, $needle, $offset): int|false {}
function grapheme_strripos($haystack, $needle, $offset): int|false {}
function grapheme_strrpos($haystack, $needle, $offset): int|false {}
function grapheme_strstr($haystack, $needle, $beforeNeedle): string|false {}
function grapheme_substr($string, $offset, $length): string|false {}
function gregoriantojd($month, $day, $year): int {}
function gzclose($stream): bool {}
function gzcompress($data, $level, $encoding): string|false {}
function gzdecode($data, $max_length): string|false {}
function gzdeflate($data, $level, $encoding): string|false {}
function gzencode($data, $level, $encoding): string|false {}
function gzeof($stream): bool {}
function gzfile($filename, $use_include_path): array|false {}
function gzgetc($stream): string|false {}
function gzgets($stream, $length): string|false {}
function gzinflate($data, $max_length): string|false {}
function gzopen($filename, $mode, $use_include_path) {}
function gzpassthru($stream): int {}
function gzputs($stream, $data, $length): int|false {}
function gzread($stream, $length): string|false {}
function gzrewind($stream): bool {}
function gzseek($stream, $offset, $whence): int {}
function gztell($stream): int|false {}
function gzuncompress($data, $max_length): string|false {}
function gzwrite($stream, $data, $length): int|false {}
function hash($algo, $data, $binary, array $options): string {}
function hash_algos(): array {}
function hash_copy(HashContext $context): HashContext {}
function hash_equals($known_string, $user_string): bool {}
function hash_file($algo, $filename, $binary, array $options): string|false {}
function hash_final(HashContext $context, $binary): string {}
function hash_hkdf($algo, $key, $length, $info, $salt): string {}
function hash_hmac($algo, $data, $key, $binary): string {}
function hash_hmac_algos(): array {}
function hash_hmac_file($algo, $filename, $key, $binary): string|false {}
function hash_init($algo, $flags, $key, array $options): HashContext {}
function hash_pbkdf2($algo, $password, $salt, $iterations, $length, $binary, array $options): string {}
function hash_update(HashContext $context, $data): true {}
function hash_update_file(HashContext $context, $filename, $stream_context): bool {}
function hash_update_stream(HashContext $context, $stream, $length): int {}
function header($header, $replace, $response_code): void {}
function header_register_callback(callable $callback): bool {}
function header_remove($name): void {}
function headers_list(): array {}
function headers_sent(&$filename, &$line): bool {}
function hebrev($string, $max_chars_per_line): string {}
function hex2bin($string): string|false {}
function hexdec($hex_string): int|float {}
function highlight_file($filename, $return): string|bool {}
function highlight_string($string, $return): string|true {}
function hrtime($as_number): array|int|float|false {}
function html_entity_decode($string, $flags, $encoding): string {}
function htmlentities($string, $flags, $encoding, $double_encode): string {}
function htmlspecialchars($string, $flags, $encoding, $double_encode): string {}
function htmlspecialchars_decode($string, $flags): string {}
function http_build_query(object|array $data, $numeric_prefix, $arg_separator, $encoding_type): string {}
function http_clear_last_response_headers(): void {}
function http_get_last_response_headers(): ?array {}
function http_response_code($response_code): int|bool {}
function hypot($x, $y): float {}
function iconv($from_encoding, $to_encoding, $string): string|false {}
function iconv_get_encoding($type): array|string|false {}
function iconv_mime_decode($string, $mode, $encoding): string|false {}
function iconv_mime_decode_headers($headers, $mode, $encoding): array|false {}
function iconv_mime_encode($field_name, $field_value, array $options): string|false {}
function iconv_set_encoding($type, $encoding): bool {}
function iconv_strlen($string, $encoding): int|false {}
function iconv_strpos($haystack, $needle, $offset, $encoding): int|false {}
function iconv_strrpos($haystack, $needle, $encoding): int|false {}
function iconv_substr($string, $offset, $length, $encoding): string|false {}
function idate($format, $timestamp): int|false {}
function idn_to_ascii($domain, $flags, $variant, &$idna_info): string|false {}
function idn_to_utf8($domain, $flags, $variant, &$idna_info): string|false {}
function ignore_user_abort($enable): int {}
function image_type_to_extension($image_type, $include_dot): string|false {}
function image_type_to_mime_type($image_type): string {}
function imageaffine(GdImage $image, array $affine, ?array $clip): GdImage|false {}
function imageaffinematrixconcat(array $matrix1, array $matrix2): array|false {}
function imageaffinematrixget($type, $options): array|false {}
function imagealphablending(GdImage $image, $enable): bool {}
function imageantialias(GdImage $image, $enable): bool {}
function imagearc(GdImage $image, $center_x, $center_y, $width, $height, $start_angle, $end_angle, $color): bool {}
function imageavif(GdImage $image, $file, $quality, $speed): bool {}
function imagebmp(GdImage $image, $file, $compressed): bool {}
function imagechar(GdImage $image, GdFont|int $font, $x, $y, $char, $color): bool {}
function imagecharup(GdImage $image, GdFont|int $font, $x, $y, $char, $color): bool {}
function imagecolorallocate(GdImage $image, $red, $green, $blue): int|false {}
function imagecolorallocatealpha(GdImage $image, $red, $green, $blue, $alpha): int|false {}
function imagecolorat(GdImage $image, $x, $y): int|false {}
function imagecolorclosest(GdImage $image, $red, $green, $blue): int {}
function imagecolorclosestalpha(GdImage $image, $red, $green, $blue, $alpha): int {}
function imagecolorclosesthwb(GdImage $image, $red, $green, $blue): int {}
function imagecolordeallocate(GdImage $image, $color): bool {}
function imagecolorexact(GdImage $image, $red, $green, $blue): int {}
function imagecolorexactalpha(GdImage $image, $red, $green, $blue, $alpha): int {}
function imagecolormatch(GdImage $image1, GdImage $image2): bool {}
function imagecolorresolve(GdImage $image, $red, $green, $blue): int {}
function imagecolorresolvealpha(GdImage $image, $red, $green, $blue, $alpha): int {}
function imagecolorset(GdImage $image, $color, $red, $green, $blue, $alpha): ?false {}
function imagecolorsforindex(GdImage $image, $color): array {}
function imagecolorstotal(GdImage $image): int {}
function imagecolortransparent(GdImage $image, $color): int {}
function imageconvolution(GdImage $image, array $matrix, $divisor, $offset): bool {}
function imagecopy(GdImage $dst_image, GdImage $src_image, $dst_x, $dst_y, $src_x, $src_y, $src_width, $src_height): bool {}
function imagecopymerge(GdImage $dst_image, GdImage $src_image, $dst_x, $dst_y, $src_x, $src_y, $src_width, $src_height, $pct): bool {}
function imagecopymergegray(GdImage $dst_image, GdImage $src_image, $dst_x, $dst_y, $src_x, $src_y, $src_width, $src_height, $pct): bool {}
function imagecopyresampled(GdImage $dst_image, GdImage $src_image, $dst_x, $dst_y, $src_x, $src_y, $dst_width, $dst_height, $src_width, $src_height): bool {}
function imagecopyresized(GdImage $dst_image, GdImage $src_image, $dst_x, $dst_y, $src_x, $src_y, $dst_width, $dst_height, $src_width, $src_height): bool {}
function imagecreate($width, $height): GdImage|false {}
function imagecreatefromavif($filename): GdImage|false {}
function imagecreatefrombmp($filename): GdImage|false {}
function imagecreatefromgd($filename): GdImage|false {}
function imagecreatefromgd2($filename): GdImage|false {}
function imagecreatefromgd2part($filename, $x, $y, $width, $height): GdImage|false {}
function imagecreatefromgif($filename): GdImage|false {}
function imagecreatefromjpeg($filename): GdImage|false {}
function imagecreatefrompng($filename): GdImage|false {}
function imagecreatefromstring($data): GdImage|false {}
function imagecreatefromtga($filename): GdImage|false {}
function imagecreatefromwbmp($filename): GdImage|false {}
function imagecreatefromwebp($filename): GdImage|false {}
function imagecreatefromxbm($filename): GdImage|false {}
function imagecreatefromxpm($filename): GdImage|false {}
function imagecreatetruecolor($width, $height): GdImage|false {}
function imagecrop(GdImage $image, array $rectangle): GdImage|false {}
function imagecropauto(GdImage $image, $mode, $threshold, $color): GdImage|false {}
function imagedashedline(GdImage $image, $x1, $y1, $x2, $y2, $color): bool {}
function imagedestroy(GdImage $image): bool {}
function imageellipse(GdImage $image, $center_x, $center_y, $width, $height, $color): bool {}
function imagefill(GdImage $image, $x, $y, $color): bool {}
function imagefilledarc(GdImage $image, $center_x, $center_y, $width, $height, $start_angle, $end_angle, $color, $style): bool {}
function imagefilledellipse(GdImage $image, $center_x, $center_y, $width, $height, $color): bool {}
function imagefilledpolygon(GdImage $image, array $points, $num_points_or_color, $color): bool {}
function imagefilledrectangle(GdImage $image, $x1, $y1, $x2, $y2, $color): bool {}
function imagefilltoborder(GdImage $image, $x, $y, $border_color, $color): bool {}
function imagefilter(GdImage $image, $filter, ...$args): bool {}
function imageflip(GdImage $image, $mode): bool {}
function imagefontheight(GdFont|int $font): int {}
function imagefontwidth(GdFont|int $font): int {}
function imageftbbox($size, $angle, $font_filename, $string, array $options): array|false {}
function imagefttext(GdImage $image, $size, $angle, $x, $y, $color, $font_filename, $text, array $options): array|false {}
function imagegammacorrect(GdImage $image, $input_gamma, $output_gamma): bool {}
function imagegd(GdImage $image, $file): bool {}
function imagegd2(GdImage $image, $file, $chunk_size, $mode): bool {}
function imagegetclip(GdImage $image): array {}
function imagegetinterpolation(GdImage $image): int {}
function imagegif(GdImage $image, $file): bool {}
function imageinterlace(GdImage $image, $enable): bool {}
function imageistruecolor(GdImage $image): bool {}
function imagejpeg(GdImage $image, $file, $quality): bool {}
function imagelayereffect(GdImage $image, $effect): bool {}
function imageline(GdImage $image, $x1, $y1, $x2, $y2, $color): bool {}
function imageloadfont($filename): GdFont|false {}
function imageopenpolygon(GdImage $image, array $points, $num_points_or_color, $color): bool {}
function imagepalettecopy(GdImage $dst, GdImage $src): void {}
function imagepalettetotruecolor(GdImage $image): bool {}
function imagepng(GdImage $image, $file, $quality, $filters): bool {}
function imagepolygon(GdImage $image, array $points, $num_points_or_color, $color): bool {}
function imagerectangle(GdImage $image, $x1, $y1, $x2, $y2, $color): bool {}
function imageresolution(GdImage $image, $resolution_x, $resolution_y): array|bool {}
function imagerotate(GdImage $image, $angle, $background_color): GdImage|false {}
function imagesavealpha(GdImage $image, $enable): bool {}
function imagescale(GdImage $image, $width, $height, $mode): GdImage|false {}
function imagesetbrush(GdImage $image, GdImage $brush): bool {}
function imagesetclip(GdImage $image, $x1, $y1, $x2, $y2): bool {}
function imagesetinterpolation(GdImage $image, $method): bool {}
function imagesetpixel(GdImage $image, $x, $y, $color): bool {}
function imagesetstyle(GdImage $image, array $style): bool {}
function imagesetthickness(GdImage $image, $thickness): bool {}
function imagesettile(GdImage $image, GdImage $tile): bool {}
function imagestring(GdImage $image, GdFont|int $font, $x, $y, $string, $color): bool {}
function imagestringup(GdImage $image, GdFont|int $font, $x, $y, $string, $color): bool {}
function imagesx(GdImage $image): int {}
function imagesy(GdImage $image): int {}
function imagetruecolortopalette(GdImage $image, $dither, $num_colors): bool {}
function imagettfbbox($size, $angle, $font_filename, $string, array $options): array|false {}
function imagettftext(GdImage $image, $size, $angle, $x, $y, $color, $font_filename, $text, array $options): array|false {}
function imagetypes(): int {}
function imagewbmp(GdImage $image, $file, $foreground_color): bool {}
function imagewebp(GdImage $image, $file, $quality): bool {}
function imagexbm(GdImage $image, $filename, $foreground_color): bool {}
function implode(array|string $separator, ?array $array): string {}
function in_array($needle, array $haystack, $strict): bool {}
function inet_ntop($ip): string|false {}
function inet_pton($ip): string|false {}
function inflate_add(InflateContext $context, $data, $flush_mode): string|false {}
function inflate_get_read_len(InflateContext $context): int {}
function inflate_get_status(InflateContext $context): int {}
function inflate_init($encoding, object|array $options): InflateContext|false {}
function ini_alter($option, $value): string|false {}
function ini_get($option): string|false {}
function ini_get_all($extension, $details): array|false {}
function ini_parse_quantity($shorthand): int {}
function ini_restore($option): void {}
function ini_set($option, $value): string|false {}
function intdiv($num1, $num2): int {}
function interface_exists($interface, $autoload): bool {}
function intl_error_name($errorCode): string {}
function intl_get_error_code(): int {}
function intl_get_error_message(): string {}
function intl_is_failure($errorCode): bool {}
function intlcal_add(IntlCalendar $calendar, $field, $value): bool {}
function intlcal_after(IntlCalendar $calendar, IntlCalendar $other): bool {}
function intlcal_before(IntlCalendar $calendar, IntlCalendar $other): bool {}
function intlcal_clear(IntlCalendar $calendar, $field): true {}
function intlcal_create_instance($timezone, $locale): ?IntlCalendar {}
function intlcal_equals(IntlCalendar $calendar, IntlCalendar $other): bool {}
function intlcal_field_difference(IntlCalendar $calendar, $timestamp, $field): int|false {}
function intlcal_from_date_time(DateTime|string $datetime, $locale): ?IntlCalendar {}
function intlcal_get(IntlCalendar $calendar, $field): int|false {}
function intlcal_get_actual_maximum(IntlCalendar $calendar, $field): int|false {}
function intlcal_get_actual_minimum(IntlCalendar $calendar, $field): int|false {}
function intlcal_get_available_locales(): array {}
function intlcal_get_day_of_week_type(IntlCalendar $calendar, $dayOfWeek): int|false {}
function intlcal_get_error_code(IntlCalendar $calendar): int|false {}
function intlcal_get_error_message(IntlCalendar $calendar): string|false {}
function intlcal_get_first_day_of_week(IntlCalendar $calendar): int|false {}
function intlcal_get_greatest_minimum(IntlCalendar $calendar, $field): int|false {}
function intlcal_get_keyword_values_for_locale($keyword, $locale, $onlyCommon): IntlIterator|false {}
function intlcal_get_least_maximum(IntlCalendar $calendar, $field): int|false {}
function intlcal_get_locale(IntlCalendar $calendar, $type): string|false {}
function intlcal_get_maximum(IntlCalendar $calendar, $field): int|false {}
function intlcal_get_minimal_days_in_first_week(IntlCalendar $calendar): int|false {}
function intlcal_get_minimum(IntlCalendar $calendar, $field): int|false {}
function intlcal_get_now(): float {}
function intlcal_get_repeated_wall_time_option(IntlCalendar $calendar): int {}
function intlcal_get_skipped_wall_time_option(IntlCalendar $calendar): int {}
function intlcal_get_time(IntlCalendar $calendar): float|false {}
function intlcal_get_time_zone(IntlCalendar $calendar): IntlTimeZone|false {}
function intlcal_get_type(IntlCalendar $calendar): string {}
function intlcal_get_weekend_transition(IntlCalendar $calendar, $dayOfWeek): int|false {}
function intlcal_in_daylight_time(IntlCalendar $calendar): bool {}
function intlcal_is_equivalent_to(IntlCalendar $calendar, IntlCalendar $other): bool {}
function intlcal_is_lenient(IntlCalendar $calendar): bool {}
function intlcal_is_set(IntlCalendar $calendar, $field): bool {}
function intlcal_is_weekend(IntlCalendar $calendar, $timestamp): bool {}
function intlcal_roll(IntlCalendar $calendar, $field, $value): bool {}
function intlcal_set(IntlCalendar $calendar, $year, $month, $dayOfMonth, $hour, $minute, $second): true {}
function intlcal_set_first_day_of_week(IntlCalendar $calendar, $dayOfWeek): true {}
function intlcal_set_lenient(IntlCalendar $calendar, $lenient): true {}
function intlcal_set_minimal_days_in_first_week(IntlCalendar $calendar, $days): true {}
function intlcal_set_repeated_wall_time_option(IntlCalendar $calendar, $option): true {}
function intlcal_set_skipped_wall_time_option(IntlCalendar $calendar, $option): true {}
function intlcal_set_time(IntlCalendar $calendar, $timestamp): bool {}
function intlcal_set_time_zone(IntlCalendar $calendar, $timezone): bool {}
function intlcal_to_date_time(IntlCalendar $calendar): DateTime|false {}
function intlgregcal_create_instance($timezoneOrYear, $localeOrMonth, $day, $hour, $minute, $second): ?IntlGregorianCalendar {}
function intlgregcal_get_gregorian_change(IntlGregorianCalendar $calendar): float {}
function intlgregcal_is_leap_year(IntlGregorianCalendar $calendar, $year): bool {}
function intlgregcal_set_gregorian_change(IntlGregorianCalendar $calendar, $timestamp): bool {}
function intltz_count_equivalent_ids($timezoneId): int|false {}
function intltz_create_default(): IntlTimeZone {}
function intltz_create_enumeration($countryOrRawOffset): IntlIterator|false {}
function intltz_create_time_zone($timezoneId): ?IntlTimeZone {}
function intltz_create_time_zone_id_enumeration($type, $region, $rawOffset): IntlIterator|false {}
function intltz_from_date_time_zone(DateTimeZone $timezone): ?IntlTimeZone {}
function intltz_get_canonical_id($timezoneId, &$isSystemId): string|false {}
function intltz_get_display_name(IntlTimeZone $timezone, $dst, $style, $locale): string|false {}
function intltz_get_dst_savings(IntlTimeZone $timezone): int {}
function intltz_get_equivalent_id($timezoneId, $offset): string|false {}
function intltz_get_error_code(IntlTimeZone $timezone): int|false {}
function intltz_get_error_message(IntlTimeZone $timezone): string|false {}
function intltz_get_gmt(): IntlTimeZone {}
function intltz_get_iana_id($timezoneId): string|false {}
function intltz_get_id(IntlTimeZone $timezone): string|false {}
function intltz_get_id_for_windows_id($timezoneId, $region): string|false {}
function intltz_get_offset(IntlTimeZone $timezone, $timestamp, $local, &$rawOffset, &$dstOffset): bool {}
function intltz_get_raw_offset(IntlTimeZone $timezone): int {}
function intltz_get_region($timezoneId): string|false {}
function intltz_get_tz_data_version(): string|false {}
function intltz_get_unknown(): IntlTimeZone {}
function intltz_get_windows_id($timezoneId): string|false {}
function intltz_has_same_rules(IntlTimeZone $timezone, IntlTimeZone $other): bool {}
function intltz_to_date_time_zone(IntlTimeZone $timezone): DateTimeZone|false {}
function intltz_use_daylight_time(IntlTimeZone $timezone): bool {}
function intval($value, $base): int {}
function ip2long($ip): int|false {}
function iptcembed($iptc_data, $filename, $spool): string|bool {}
function iptcparse($iptc_block): array|false {}
function is_a($object_or_class, $class, $allow_string): bool {}
function is_array($value): bool {}
function is_bool($value): bool {}
function is_callable($value, $syntax_only, &$callable_name): bool {}
function is_countable($value): bool {}
function is_dir($filename): bool {}
function is_double($value): bool {}
function is_executable($filename): bool {}
function is_file($filename): bool {}
function is_finite($num): bool {}
function is_float($value): bool {}
function is_infinite($num): bool {}
function is_int($value): bool {}
function is_integer($value): bool {}
function is_iterable($value): bool {}
function is_link($filename): bool {}
function is_long($value): bool {}
function is_nan($num): bool {}
function is_null($value): bool {}
function is_numeric($value): bool {}
function is_object($value): bool {}
function is_readable($filename): bool {}
function is_resource($value): bool {}
function is_scalar($value): bool {}
function is_string($value): bool {}
function is_subclass_of($object_or_class, $class, $allow_string): bool {}
function is_uploaded_file($filename): bool {}
function is_writable($filename): bool {}
function is_writeable($filename): bool {}
function iterator_apply(Traversable $iterator, callable $callback, ?array $args): int {}
function iterator_count(Traversable|array $iterator): int {}
/**
* @template K
* @template T
* @param Traversable<K, T>|array<K, T> $iterator
* @return array<K, T> */
function iterator_to_array(Traversable|array $iterator, $preserve_keys): array {}
function jddayofweek($julian_day, $mode): string|int {}
function jdmonthname($julian_day, $mode): string {}
function jdtofrench($julian_day): string {}
function jdtogregorian($julian_day): string {}
function jdtojewish($julian_day, $hebrew, $flags): string {}
function jdtojulian($julian_day): string {}
function jdtounix($julian_day): int {}
function jewishtojd($month, $day, $year): int {}
function join(array|string $separator, ?array $array): string {}
function json_decode($json, $associative, $depth, $flags): mixed {}
function json_encode($value, $flags, $depth): string|false {}
function json_last_error(): int {}
function json_last_error_msg(): string {}
function json_validate($json, $depth, $flags): bool {}
function juliantojd($month, $day, $year): int {}
function key(object|array $array): string|int|null {}
function key_exists($key, array $array): bool {}
function krsort(array &$array, $flags): true {}
function ksort(array &$array, $flags): true {}
function lcfirst($string): string {}
function lcg_value(): float {}
function lchgrp($filename, $group): bool {}
function lchown($filename, $user): bool {}
function levenshtein($string1, $string2, $insertion_cost, $replacement_cost, $deletion_cost): int {}
function libxml_clear_errors(): void {}
function libxml_disable_entity_loader($disable): bool {}
function libxml_get_errors(): array {}
function libxml_get_external_entity_loader(): ?callable {}
function libxml_get_last_error(): LibXMLError|false {}
function libxml_set_external_entity_loader(?callable $resolver_function): bool {}
function libxml_set_streams_context($context): void {}
function libxml_use_internal_errors($use_errors): bool {}
function link($target, $link): bool {}
function linkinfo($path): int|false {}
function locale_accept_from_http($header): string|false {}
function locale_canonicalize($locale): ?string {}
function locale_compose(array $subtags): string|false {}
function locale_filter_matches($languageTag, $locale, $canonicalize): ?bool {}
function locale_get_all_variants($locale): ?array {}
function locale_get_default(): string {}
function locale_get_display_language($locale, $displayLocale): string|false {}
function locale_get_display_name($locale, $displayLocale): string|false {}
function locale_get_display_region($locale, $displayLocale): string|false {}
function locale_get_display_script($locale, $displayLocale): string|false {}
function locale_get_display_variant($locale, $displayLocale): string|false {}
function locale_get_keywords($locale): array|false|null {}
function locale_get_primary_language($locale): ?string {}
function locale_get_region($locale): ?string {}
function locale_get_script($locale): ?string {}
function locale_lookup(array $languageTag, $locale, $canonicalize, $defaultLocale): ?string {}
function locale_parse($locale): ?array {}
function locale_set_default($locale): true {}
function localeconv(): array {}
function localtime($timestamp, $associative): array {}
function log($num, $base): float {}
function log10($num): float {}
function log1p($num): float {}
function long2ip($ip): string {}
function lstat($filename): array|false {}
function ltrim($string, $characters): string {}
function mail($to, $subject, $message, array|string $additional_headers, $additional_params): bool {}
/**
* @template T
* @param T $value
* @param T ...$values
* @return T */
function max($value, ...$values): mixed {}
function mb_check_encoding(array|string|null $value, $encoding): bool {}
function mb_chr($codepoint, $encoding): string|false {}
function mb_convert_case($string, $mode, $encoding): string {}
function mb_convert_encoding(array|string $string, $to_encoding, array|string|null $from_encoding): array|string|false {}
function mb_convert_kana($string, $mode, $encoding): string {}
function mb_convert_variables($to_encoding, array|string $from_encoding, mixed &$var, mixed &...$vars): string|false {}
function mb_decode_mimeheader($string): string {}
function mb_decode_numericentity($string, array $map, $encoding): string {}
function mb_detect_encoding($string, array|string|null $encodings, $strict): string|false {}
function mb_detect_order(array|string|null $encoding): array|bool {}
function mb_encode_mimeheader($string, $charset, $transfer_encoding, $newline, $indent): string {}
function mb_encode_numericentity($string, array $map, $encoding, $hex): string {}
function mb_encoding_aliases($encoding): array {}
function mb_ereg($pattern, $string, &$matches): bool {}
function mb_ereg_match($pattern, $string, $options): bool {}
function mb_ereg_replace($pattern, $replacement, $string, $options): string|false|null {}
function mb_ereg_replace_callback($pattern, callable $callback, $string, $options): string|false|null {}
function mb_ereg_search($pattern, $options): bool {}
function mb_ereg_search_getpos(): int {}
function mb_ereg_search_getregs(): array|false {}
function mb_ereg_search_init($string, $pattern, $options): bool {}
function mb_ereg_search_pos($pattern, $options): array|false {}
function mb_ereg_search_regs($pattern, $options): array|false {}
function mb_ereg_search_setpos($offset): bool {}
function mb_eregi($pattern, $string, &$matches): bool {}
function mb_eregi_replace($pattern, $replacement, $string, $options): string|false|null {}
function mb_get_info($type): array|string|int|false|null {}
function mb_http_input($type): array|string|false {}
function mb_http_output($encoding): string|bool {}
function mb_internal_encoding($encoding): string|bool {}
function mb_language($language): string|bool {}
function mb_lcfirst($string, $encoding): string {}
function mb_list_encodings(): array {}
function mb_ltrim($string, $characters, $encoding): string {}
function mb_ord($string, $encoding): int|false {}
function mb_output_handler($string, $status): string {}
function mb_parse_str($string, &$result): bool {}
function mb_preferred_mime_name($encoding): string|false {}
function mb_regex_encoding($encoding): string|bool {}
function mb_regex_set_options($options): string {}
function mb_rtrim($string, $characters, $encoding): string {}
function mb_scrub($string, $encoding): string {}
function mb_send_mail($to, $subject, $message, array|string $additional_headers, $additional_params): bool {}
function mb_split($pattern, $string, $limit): array|false {}
function mb_str_pad($string, $length, $pad_string, $pad_type, $encoding): string {}
function mb_str_split($string, $length, $encoding): array {}
function mb_strcut($string, $start, $length, $encoding): string {}
function mb_strimwidth($string, $start, $width, $trim_marker, $encoding): string {}
function mb_stripos($haystack, $needle, $offset, $encoding): int|false {}
function mb_stristr($haystack, $needle, $before_needle, $encoding): string|false {}
function mb_strlen($string, $encoding): int {}
function mb_strpos($haystack, $needle, $offset, $encoding): int|false {}
function mb_strrchr($haystack, $needle, $before_needle, $encoding): string|false {}
function mb_strrichr($haystack, $needle, $before_needle, $encoding): string|false {}
function mb_strripos($haystack, $needle, $offset, $encoding): int|false {}
function mb_strrpos($haystack, $needle, $offset, $encoding): int|false {}
function mb_strstr($haystack, $needle, $before_needle, $encoding): string|false {}
function mb_strtolower($string, $encoding): string {}
function mb_strtoupper($string, $encoding): string {}
function mb_strwidth($string, $encoding): int {}
function mb_substitute_character($substitute_character): string|int|bool {}
function mb_substr($string, $start, $length, $encoding): string {}
function mb_substr_count($haystack, $needle, $encoding): int {}
function mb_trim($string, $characters, $encoding): string {}
function mb_ucfirst($string, $encoding): string {}
function md5($string, $binary): string {}
function md5_file($filename, $binary): string|false {}
function memory_get_peak_usage($real_usage): int {}
function memory_get_usage($real_usage): int {}
function memory_reset_peak_usage(): void {}
function metaphone($string, $max_phonemes): string {}
function method_exists($object_or_class, $method): bool {}
function mhash($algo, $data, $key): string|false {}
function mhash_count(): int {}
function mhash_get_block_size($algo): int|false {}
function mhash_get_hash_name($algo): string|false {}
function mhash_keygen_s2k($algo, $password, $salt, $length): string|false {}
function microtime($as_float): string|float {}
function mime_content_type($filename): string|false {}
/**
* @template T
* @param T $value
* @param T ...$values
* @return T */
function min($value, ...$values): mixed {}
function mkdir($directory, $permissions, $recursive, $context): bool {}
function mktime($hour, $minute, $second, $month, $day, $year): int|false {}
function move_uploaded_file($from, $to): bool {}
function msg_get_queue($key, $permissions): SysvMessageQueue|false {}
function msg_queue_exists($key): bool {}
function msg_receive(SysvMessageQueue $queue, $desired_message_type, &$received_message_type, $max_message_size, mixed &$message, $unserialize, $flags, &$error_code): bool {}
function msg_remove_queue(SysvMessageQueue $queue): bool {}
function msg_send(SysvMessageQueue $queue, $message_type, $message, $serialize, $blocking, &$error_code): bool {}
function msg_set_queue(SysvMessageQueue $queue, array $data): bool {}
function msg_stat_queue(SysvMessageQueue $queue): array|false {}
function msgfmt_create($locale, $pattern): ?MessageFormatter {}
function msgfmt_format(MessageFormatter $formatter, array $values): string|false {}
function msgfmt_format_message($locale, $pattern, array $values): string|false {}
function msgfmt_get_error_code(MessageFormatter $formatter): int {}
function msgfmt_get_error_message(MessageFormatter $formatter): string {}
function msgfmt_get_locale(MessageFormatter $formatter): string {}
function msgfmt_get_pattern(MessageFormatter $formatter): string|false {}
function msgfmt_parse(MessageFormatter $formatter, $string): array|false {}
function msgfmt_parse_message($locale, $pattern, $message): array|false {}
function msgfmt_set_pattern(MessageFormatter $formatter, $pattern): bool {}
function mt_getrandmax(): int {}
function mt_rand($min, $max): int {}
function mt_srand($seed, $mode): void {}
function natcasesort(array &$array): true {}
function natsort(array &$array): true {}
function net_get_interfaces(): array|false {}
/**
* @template T
* @param array<T> $array
* @return T|false */
function next(object|array &$array): mixed {}
function ngettext($singular, $plural, $count): string {}
function nl2br($string, $use_xhtml): string {}
function nl_langinfo($item): string|false {}
function normalizer_get_raw_decomposition($string, $form): ?string {}
function normalizer_is_normalized($string, $form): bool {}
function normalizer_normalize($string, $form): string|false {}
function number_format($num, $decimals, $decimal_separator, $thousands_separator): string {}
function numfmt_create($locale, $style, $pattern): ?NumberFormatter {}
function numfmt_format(NumberFormatter $formatter, $num, $type): string|false {}
function numfmt_format_currency(NumberFormatter $formatter, $amount, $currency): string|false {}
function numfmt_get_attribute(NumberFormatter $formatter, $attribute): int|float|false {}
function numfmt_get_error_code(NumberFormatter $formatter): int {}
function numfmt_get_error_message(NumberFormatter $formatter): string {}
function numfmt_get_locale(NumberFormatter $formatter, $type): string|false {}
function numfmt_get_pattern(NumberFormatter $formatter): string|false {}
function numfmt_get_symbol(NumberFormatter $formatter, $symbol): string|false {}
function numfmt_get_text_attribute(NumberFormatter $formatter, $attribute): string|false {}
function numfmt_parse(NumberFormatter $formatter, $string, $type, &$offset): int|float|false {}
function numfmt_parse_currency(NumberFormatter $formatter, $string, &$currency, &$offset): float|false {}
function numfmt_set_attribute(NumberFormatter $formatter, $attribute, $value): bool {}
function numfmt_set_pattern(NumberFormatter $formatter, $pattern): bool {}
function numfmt_set_symbol(NumberFormatter $formatter, $symbol, $value): bool {}
function numfmt_set_text_attribute(NumberFormatter $formatter, $attribute, $value): bool {}
function ob_clean(): bool {}
function ob_end_clean(): bool {}
function ob_end_flush(): bool {}
function ob_flush(): bool {}
function ob_get_clean(): string|false {}
function ob_get_contents(): string|false {}
function ob_get_flush(): string|false {}
function ob_get_length(): int|false {}
function ob_get_level(): int {}
function ob_get_status($full_status): array {}
function ob_gzhandler($data, $flags): string|false {}
function ob_implicit_flush($enable): void {}
function ob_list_handlers(): array {}
function ob_start($callback, $chunk_size, $flags): bool {}
function octdec($octal_string): int|float {}
function opcache_compile_file($filename): bool {}
function opcache_get_configuration(): array|false {}
function opcache_get_status($include_scripts): array|false {}
function opcache_invalidate($filename, $force): bool {}
function opcache_is_script_cached($filename): bool {}
function opcache_jit_blacklist(Closure $closure): void {}
function opcache_reset(): bool {}
function opendir($directory, $context) {}
function openlog($prefix, $flags, $facility): true {}
function openssl_cipher_iv_length($cipher_algo): int|false {}
function openssl_cipher_key_length($cipher_algo): int|false {}
function openssl_cms_decrypt($input_filename, $output_filename, $certificate, $private_key, $encoding): bool {}
function openssl_cms_encrypt($input_filename, $output_filename, $certificate, ?array $headers, $flags, $encoding, $cipher_algo): bool {}
function openssl_cms_read($input_filename, &$certificates): bool {}
function openssl_cms_sign($input_filename, $output_filename, OpenSSLCertificate|string $certificate, $private_key, ?array $headers, $flags, $encoding, $untrusted_certificates_filename): bool {}
function openssl_cms_verify($input_filename, $flags, $certificates, array $ca_info, $untrusted_certificates_filename, $content, $pk7, $sigfile, $encoding): bool {}
function openssl_csr_export(OpenSSLCertificateSigningRequest|string $csr, &$output, $no_text): bool {}
function openssl_csr_export_to_file(OpenSSLCertificateSigningRequest|string $csr, $output_filename, $no_text): bool {}
function openssl_csr_get_public_key(OpenSSLCertificateSigningRequest|string $csr, $short_names): OpenSSLAsymmetricKey|false {}
function openssl_csr_get_subject(OpenSSLCertificateSigningRequest|string $csr, $short_names): array|false {}
function openssl_csr_new(array $distinguished_names, &$private_key, ?array $options, ?array $extra_attributes): OpenSSLCertificateSigningRequest|bool {}
function openssl_csr_sign(OpenSSLCertificateSigningRequest|string $csr, OpenSSLCertificate|string|null $ca_certificate, $private_key, $days, ?array $options, $serial, $serial_hex): OpenSSLCertificate|false {}
function openssl_decrypt($data, $cipher_algo, $passphrase, $options, $iv, $tag, $aad): string|false {}
function openssl_dh_compute_key($public_key, OpenSSLAsymmetricKey $private_key): string|false {}
function openssl_digest($data, $digest_algo, $binary): string|false {}
function openssl_encrypt($data, $cipher_algo, $passphrase, $options, $iv, &$tag, $aad, $tag_length): string|false {}
function openssl_error_string(): string|false {}
function openssl_free_key(OpenSSLAsymmetricKey $key): void {}
function openssl_get_cert_locations(): array {}
function openssl_get_cipher_methods($aliases): array {}
function openssl_get_curve_names(): array|false {}
function openssl_get_md_methods($aliases): array {}
function openssl_get_privatekey($private_key, $passphrase): OpenSSLAsymmetricKey|false {}
function openssl_get_publickey($public_key): OpenSSLAsymmetricKey|false {}
function openssl_open($data, &$output, $encrypted_key, $private_key, $cipher_algo, $iv): bool {}
function openssl_pbkdf2($password, $salt, $key_length, $iterations, $digest_algo): string|false {}
function openssl_pkcs12_export(OpenSSLCertificate|string $certificate, &$output, $private_key, $passphrase, array $options): bool {}
function openssl_pkcs12_export_to_file(OpenSSLCertificate|string $certificate, $output_filename, $private_key, $passphrase, array $options): bool {}
function openssl_pkcs12_read($pkcs12, &$certificates, $passphrase): bool {}
function openssl_pkcs7_decrypt($input_filename, $output_filename, $certificate, $private_key): bool {}
function openssl_pkcs7_encrypt($input_filename, $output_filename, $certificate, ?array $headers, $flags, $cipher_algo): bool {}
function openssl_pkcs7_read($data, &$certificates): bool {}
function openssl_pkcs7_sign($input_filename, $output_filename, OpenSSLCertificate|string $certificate, $private_key, ?array $headers, $flags, $untrusted_certificates_filename): bool {}
function openssl_pkcs7_verify($input_filename, $flags, $signers_certificates_filename, array $ca_info, $untrusted_certificates_filename, $content, $output_filename): int|bool {}
function openssl_pkey_derive($public_key, $private_key, $key_length): string|false {}
function openssl_pkey_export($key, &$output, $passphrase, ?array $options): bool {}
function openssl_pkey_export_to_file($key, $output_filename, $passphrase, ?array $options): bool {}
function openssl_pkey_free(OpenSSLAsymmetricKey $key): void {}
function openssl_pkey_get_details(OpenSSLAsymmetricKey $key): array|false {}
function openssl_pkey_get_private($private_key, $passphrase): OpenSSLAsymmetricKey|false {}
function openssl_pkey_get_public($public_key): OpenSSLAsymmetricKey|false {}
function openssl_pkey_new(?array $options): OpenSSLAsymmetricKey|false {}
function openssl_private_decrypt($data, &$decrypted_data, $private_key, $padding): bool {}
function openssl_private_encrypt($data, &$encrypted_data, $private_key, $padding): bool {}
function openssl_public_decrypt($data, &$decrypted_data, $public_key, $padding): bool {}
function openssl_public_encrypt($data, &$encrypted_data, $public_key, $padding): bool {}
function openssl_random_pseudo_bytes($length, &$strong_result): string {}
function openssl_seal($data, &$sealed_data, &$encrypted_keys, array $public_key, $cipher_algo, &$iv): int|false {}
function openssl_sign($data, &$signature, $private_key, $algorithm): bool {}
function openssl_spki_export($spki): string|false {}
function openssl_spki_export_challenge($spki): string|false {}
function openssl_spki_new(OpenSSLAsymmetricKey $private_key, $challenge, $digest_algo): string|false {}
function openssl_spki_verify($spki): bool {}
function openssl_verify($data, $signature, $public_key, $algorithm): int|false {}
function openssl_x509_check_private_key(OpenSSLCertificate|string $certificate, $private_key): bool {}
function openssl_x509_checkpurpose(OpenSSLCertificate|string $certificate, $purpose, array $ca_info, $untrusted_certificates_file): int|bool {}
function openssl_x509_export(OpenSSLCertificate|string $certificate, &$output, $no_text): bool {}
function openssl_x509_export_to_file(OpenSSLCertificate|string $certificate, $output_filename, $no_text): bool {}
function openssl_x509_fingerprint(OpenSSLCertificate|string $certificate, $digest_algo, $binary): string|false {}
function openssl_x509_free(OpenSSLCertificate $certificate): void {}
function openssl_x509_parse(OpenSSLCertificate|string $certificate, $short_names): array|false {}
function openssl_x509_read(OpenSSLCertificate|string $certificate): OpenSSLCertificate|false {}
function openssl_x509_verify(OpenSSLCertificate|string $certificate, $public_key): int {}
function ord($character): int {}
function output_add_rewrite_var($name, $value): bool {}
function output_reset_rewrite_vars(): bool {}
function pack($format, ...$values): string {}
function parse_ini_file($filename, $process_sections, $scanner_mode): array|false {}
function parse_ini_string($ini_string, $process_sections, $scanner_mode): array|false {}
function parse_str($string, &$result): void {}
function parse_url($url, $component): array|string|int|false|null {}
function passthru($command, &$result_code): ?false {}
function password_algos(): array {}
function password_get_info($hash): array {}
function password_hash($password, $algo, array $options): string {}
function password_needs_rehash($hash, $algo, array $options): bool {}
function password_verify($password, $hash): bool {}
function pathinfo($path, $flags): array|string {}
function pclose($handle): int {}
function pcntl_alarm($seconds): int {}
function pcntl_async_signals($enable): bool {}
function pcntl_errno(): int {}
function pcntl_exec($path, array $args, array $env_vars): bool {}
function pcntl_fork(): int {}
function pcntl_get_last_error(): int {}
function pcntl_getcpu(): int {}
function pcntl_getcpuaffinity($process_id): array|false {}
function pcntl_getpriority($process_id, $mode): int|false {}
function pcntl_setcpuaffinity($process_id, array $cpu_ids): bool {}
function pcntl_setns($process_id, $nstype): bool {}
function pcntl_setpriority($priority, $process_id, $mode): bool {}
function pcntl_signal($signal, $handler, $restart_syscalls): bool {}
function pcntl_signal_dispatch(): bool {}
function pcntl_signal_get_handler($signal) {}
function pcntl_sigprocmask($mode, array $signals, &$old_signals): bool {}
function pcntl_sigtimedwait(array $signals, &$info, $seconds, $nanoseconds): int|false {}
function pcntl_sigwaitinfo(array $signals, &$info): int|false {}
function pcntl_strerror($error_code): string {}
function pcntl_unshare($flags): bool {}
function pcntl_wait(&$status, $flags, &$resource_usage): int {}
function pcntl_waitid($idtype, $id, &$info, $flags): bool {}
function pcntl_waitpid($process_id, &$status, $flags, &$resource_usage): int {}
function pcntl_wexitstatus($status): int|false {}
function pcntl_wifcontinued($status): bool {}
function pcntl_wifexited($status): bool {}
function pcntl_wifsignaled($status): bool {}
function pcntl_wifstopped($status): bool {}
function pcntl_wstopsig($status): int|false {}
function pcntl_wtermsig($status): int|false {}
function pdo_drivers(): array {}
function pfsockopen($hostname, $port, &$error_code, &$error_message, $timeout) {}
function php_ini_loaded_file(): string|false {}
function php_ini_scanned_files(): string|false {}
function php_sapi_name(): string|false {}
function php_strip_whitespace($filename): string {}
function php_uname($mode): string {}
function phpcredits($flags): true {}
function phpinfo($flags): true {}
function phpversion($extension): string|false {}
function pi(): float {}
function popen($command, $mode) {}
function pos(object|array $array): mixed {}
function posix_access($filename, $flags): bool {}
function posix_ctermid(): string|false {}
function posix_eaccess($filename, $flags): bool {}
function posix_errno(): int {}
function posix_fpathconf($file_descriptor, $name): int|false {}
function posix_get_last_error(): int {}
function posix_getcwd(): string|false {}
function posix_getegid(): int {}
function posix_geteuid(): int {}
function posix_getgid(): int {}
function posix_getgrgid($group_id): array|false {}
function posix_getgrnam($name): array|false {}
function posix_getgroups(): array|false {}
function posix_getlogin(): string|false {}
function posix_getpgid($process_id): int|false {}
function posix_getpgrp(): int {}
function posix_getpid(): int {}
function posix_getppid(): int {}
function posix_getpwnam($username): array|false {}
function posix_getpwuid($user_id): array|false {}
function posix_getrlimit($resource): array|false {}
function posix_getsid($process_id): int|false {}
function posix_getuid(): int {}
function posix_initgroups($username, $group_id): bool {}
function posix_isatty($file_descriptor): bool {}
function posix_kill($process_id, $signal): bool {}
function posix_mkfifo($filename, $permissions): bool {}
function posix_mknod($filename, $flags, $major, $minor): bool {}
function posix_pathconf($path, $name): int|false {}
function posix_setegid($group_id): bool {}
function posix_seteuid($user_id): bool {}
function posix_setgid($group_id): bool {}
function posix_setpgid($process_id, $process_group_id): bool {}
function posix_setrlimit($resource, $soft_limit, $hard_limit): bool {}
function posix_setsid(): int {}
function posix_setuid($user_id): bool {}
function posix_strerror($error_code): string {}
function posix_sysconf($conf_id): int {}
function posix_times(): array|false {}
function posix_ttyname($file_descriptor): string|false {}
function posix_uname(): array|false {}
function pow($num, $exponent): object|int|float {}
function preg_filter(array|string $pattern, array|string $replacement, array|string $subject, $limit, &$count): array|string|null {}
function preg_grep($pattern, array $array, $flags): array|false {}
function preg_last_error(): int {}
function preg_last_error_msg(): string {}
function preg_match($pattern, $subject, &$matches, $flags, $offset): int|false {}
function preg_match_all($pattern, $subject, &$matches, $flags, $offset): int|false {}
function preg_quote($str, $delimiter): string {}
function preg_replace(array|string $pattern, array|string $replacement, array|string $subject, $limit, &$count): array|string|null {}
function preg_replace_callback(array|string $pattern, callable $callback, array|string $subject, $limit, &$count, $flags): array|string|null {}
function preg_replace_callback_array(array $pattern, array|string $subject, $limit, &$count, $flags): array|string|null {}
function preg_split($pattern, $subject, $limit, $flags): array|false {}
/**
* @template T
* @param array<T> $array
* @return T|false */
function prev(object|array &$array): mixed {}
function print_r($value, $return): string|true {}
function printf($format, ...$values): int {}
function proc_close($process): int {}
function proc_get_status($process): array {}
function proc_nice($priority): bool {}
function proc_open(array|string $command, array $descriptor_spec, &$pipes, $cwd, ?array $env_vars, ?array $options) {}
function proc_terminate($process, $signal): bool {}
function property_exists($object_or_class, $property): bool {}
function putenv($assignment): bool {}
function quoted_printable_decode($string): string {}
function quoted_printable_encode($string): string {}
function quotemeta($string): string {}
function rad2deg($num): float {}
function rand($min, $max): int {}
function random_bytes($length): string {}
function random_int($min, $max): int {}
function range($start, $end, $step): array {}
function rawurldecode($string): string {}
function rawurlencode($string): string {}
function readdir($dir_handle): string|false {}
function readfile($filename, $use_include_path, $context): int|false {}
function readgzfile($filename, $use_include_path): int|false {}
function readline($prompt): string|false {}
function readline_add_history($prompt): bool {}
function readline_callback_handler_install($prompt, callable $callback): bool {}
function readline_callback_handler_remove(): bool {}
function readline_callback_read_char(): void {}
function readline_clear_history(): bool {}
function readline_completion_function(callable $callback): bool {}
function readline_info($var_name, $value): mixed {}
function readline_list_history(): array {}
function readline_on_new_line(): void {}
function readline_read_history($filename): bool {}
function readline_redisplay(): void {}
function readline_write_history($filename): bool {}
function readlink($path): string|false {}
function realpath($path): string|false {}
function realpath_cache_get(): array {}
function realpath_cache_size(): int {}
function register_shutdown_function(callable $callback, ...$args): void {}
function register_tick_function(callable $callback, ...$args): bool {}
function rename($from, $to, $context): bool {}
function request_parse_body(?array $options): array {}
/**
* @template T
* @param array<T> $array
* @return T|false */
function reset(object|array &$array): mixed {}
function resourcebundle_count(ResourceBundle $bundle): int {}
function resourcebundle_create($locale, $bundle, $fallback): ?ResourceBundle {}
function resourcebundle_get(ResourceBundle $bundle, $index, $fallback): ResourceBundle|array|string|int|null {}
function resourcebundle_get_error_code(ResourceBundle $bundle): int {}
function resourcebundle_get_error_message(ResourceBundle $bundle): string {}
function resourcebundle_locales($bundle): array|false {}
function restore_error_handler(): true {}
function restore_exception_handler(): true {}
function rewind($stream): bool {}
function rewinddir($dir_handle): void {}
function rmdir($directory, $context): bool {}
function round($num, $precision, RoundingMode|int $mode): float {}
function rsort(array &$array, $flags): true {}
function rtrim($string, $characters): string {}
function scandir($directory, $sorting_order, $context): array|false {}
function sem_acquire(SysvSemaphore $semaphore, $non_blocking): bool {}
function sem_get($key, $max_acquire, $permissions, $auto_release): SysvSemaphore|false {}
function sem_release(SysvSemaphore $semaphore): bool {}
function sem_remove(SysvSemaphore $semaphore): bool {}
function serialize($value): string {}
function session_abort(): bool {}
function session_cache_expire($value): int|false {}
function session_cache_limiter($value): string|false {}
function session_commit(): bool {}
function session_create_id($prefix): string|false {}
function session_decode($data): bool {}
function session_destroy(): bool {}
function session_encode(): string|false {}
function session_gc(): int|false {}
function session_get_cookie_params(): array {}
function session_id($id): string|false {}
function session_module_name($module): string|false {}
function session_name($name): string|false {}
function session_regenerate_id($delete_old_session): bool {}
function session_register_shutdown(): void {}
function session_reset(): bool {}
function session_save_path($path): string|false {}
function session_set_cookie_params(array|int $lifetime_or_options, $path, $domain, $secure, $httponly): bool {}
function session_set_save_handler($open, $close, callable $read, callable $write, callable $destroy, callable $gc, ?callable $create_sid, ?callable $validate_sid, ?callable $update_timestamp): bool {}
function session_start(array $options): bool {}
function session_status(): int {}
function session_unset(): bool {}
function session_write_close(): bool {}
function set_error_handler(?callable $callback, $error_levels) {}
function set_exception_handler(?callable $callback) {}
function set_file_buffer($stream, $size): int {}
function set_include_path($include_path): string|false {}
function set_time_limit($seconds): bool {}
function setcookie($name, $value, array|int $expires_or_options, $path, $domain, $secure, $httponly): bool {}
function setlocale($category, $locales, ...$rest): string|false {}
function setrawcookie($name, $value, array|int $expires_or_options, $path, $domain, $secure, $httponly): bool {}
function settype(mixed &$var, $type): bool {}
function sha1($string, $binary): string {}
function sha1_file($filename, $binary): string|false {}
function shell_exec($command): string|false|null {}
function shm_attach($key, $size, $permissions): SysvSharedMemory|false {}
function shm_detach(SysvSharedMemory $shm): bool {}
function shm_get_var(SysvSharedMemory $shm, $key): mixed {}
function shm_has_var(SysvSharedMemory $shm, $key): bool {}
function shm_put_var(SysvSharedMemory $shm, $key, $value): bool {}
function shm_remove(SysvSharedMemory $shm): bool {}
function shm_remove_var(SysvSharedMemory $shm, $key): bool {}
function shmop_close(Shmop $shmop): void {}
function shmop_delete(Shmop $shmop): bool {}
function shmop_open($key, $mode, $permissions, $size): Shmop|false {}
function shmop_read(Shmop $shmop, $offset, $size): string {}
function shmop_size(Shmop $shmop): int {}
function shmop_write(Shmop $shmop, $data, $offset): int {}
function show_source($filename, $return): string|bool {}
function shuffle(array &$array): true {}
function similar_text($string1, $string2, &$percent): int {}
function simplexml_import_dom($node, $class_name): ?SimpleXMLElement {}
function simplexml_load_file($filename, $class_name, $options, $namespace_or_prefix, $is_prefix): SimpleXMLElement|false {}
function simplexml_load_string($data, $class_name, $options, $namespace_or_prefix, $is_prefix): SimpleXMLElement|false {}
function sin($num): float {}
function sinh($num): float {}
function sizeof(Countable|array $value, $mode): int {}
function sleep($seconds): int {}
function socket_accept(Socket $socket): Socket|false {}
function socket_addrinfo_bind(AddressInfo $address): Socket|false {}
function socket_addrinfo_connect(AddressInfo $address): Socket|false {}
function socket_addrinfo_explain(AddressInfo $address): array {}
function socket_addrinfo_lookup($host, $service, array $hints): array|false {}
function socket_atmark(Socket $socket): bool {}
function socket_bind(Socket $socket, $address, $port): bool {}
function socket_clear_error(?Socket $socket): void {}
function socket_close(Socket $socket): void {}
function socket_cmsg_space($level, $type, $num): ?int {}
function socket_connect(Socket $socket, $address, $port): bool {}
function socket_create($domain, $type, $protocol): Socket|false {}
function socket_create_listen($port, $backlog): Socket|false {}
function socket_create_pair($domain, $type, $protocol, &$pair): bool {}
function socket_export_stream(Socket $socket) {}
function socket_get_option(Socket $socket, $level, $option): array|int|false {}
function socket_get_status($stream): array {}
function socket_getopt(Socket $socket, $level, $option): array|int|false {}
function socket_getpeername(Socket $socket, &$address, &$port): bool {}
function socket_getsockname(Socket $socket, &$address, &$port): bool {}
function socket_import_stream($stream): Socket|false {}
function socket_last_error(?Socket $socket): int {}
function socket_listen(Socket $socket, $backlog): bool {}
function socket_read(Socket $socket, $length, $mode): string|false {}
function socket_recv(Socket $socket, &$data, $length, $flags): int|false {}
function socket_recvfrom(Socket $socket, &$data, $length, $flags, &$address, &$port): int|false {}
function socket_recvmsg(Socket $socket, array &$message, $flags): int|false {}
function socket_select(?array &$read, ?array &$write, ?array &$except, $seconds, $microseconds): int|false {}
function socket_send(Socket $socket, $data, $length, $flags): int|false {}
function socket_sendmsg(Socket $socket, array $message, $flags): int|false {}
function socket_sendto(Socket $socket, $data, $length, $flags, $address, $port): int|false {}
function socket_set_block(Socket $socket): bool {}
function socket_set_blocking($stream, $enable): bool {}
function socket_set_nonblock(Socket $socket): bool {}
function socket_set_option(Socket $socket, $level, $option, $value): bool {}
function socket_set_timeout($stream, $seconds, $microseconds): bool {}
function socket_setopt(Socket $socket, $level, $option, $value): bool {}
function socket_shutdown(Socket $socket, $mode): bool {}
function socket_strerror($error_code): string {}
function socket_write(Socket $socket, $data, $length): int|false {}
function sodium_add(string &$string1, $string2): void {}
function sodium_base642bin($string, $id, $ignore): string {}
function sodium_bin2base64($string, $id): string {}
function sodium_bin2hex($string): string {}
function sodium_compare($string1, $string2): int {}
function sodium_crypto_aead_aes256gcm_decrypt($ciphertext, $additional_data, $nonce, $key): string|false {}
function sodium_crypto_aead_aes256gcm_encrypt($message, $additional_data, $nonce, $key): string {}
function sodium_crypto_aead_aes256gcm_is_available(): bool {}
function sodium_crypto_aead_aes256gcm_keygen(): string {}
function sodium_crypto_aead_chacha20poly1305_decrypt($ciphertext, $additional_data, $nonce, $key): string|false {}
function sodium_crypto_aead_chacha20poly1305_encrypt($message, $additional_data, $nonce, $key): string {}
function sodium_crypto_aead_chacha20poly1305_ietf_decrypt($ciphertext, $additional_data, $nonce, $key): string|false {}
function sodium_crypto_aead_chacha20poly1305_ietf_encrypt($message, $additional_data, $nonce, $key): string {}
function sodium_crypto_aead_chacha20poly1305_ietf_keygen(): string {}
function sodium_crypto_aead_chacha20poly1305_keygen(): string {}
function sodium_crypto_aead_xchacha20poly1305_ietf_decrypt($ciphertext, $additional_data, $nonce, $key): string|false {}
function sodium_crypto_aead_xchacha20poly1305_ietf_encrypt($message, $additional_data, $nonce, $key): string {}
function sodium_crypto_aead_xchacha20poly1305_ietf_keygen(): string {}
function sodium_crypto_auth($message, $key): string {}
function sodium_crypto_auth_keygen(): string {}
function sodium_crypto_auth_verify($mac, $message, $key): bool {}
function sodium_crypto_box($message, $nonce, $key_pair): string {}
function sodium_crypto_box_keypair(): string {}
function sodium_crypto_box_keypair_from_secretkey_and_publickey($secret_key, $public_key): string {}
function sodium_crypto_box_open($ciphertext, $nonce, $key_pair): string|false {}
function sodium_crypto_box_publickey($key_pair): string {}
function sodium_crypto_box_publickey_from_secretkey($secret_key): string {}
function sodium_crypto_box_seal($message, $public_key): string {}
function sodium_crypto_box_seal_open($ciphertext, $key_pair): string|false {}
function sodium_crypto_box_secretkey($key_pair): string {}
function sodium_crypto_box_seed_keypair($seed): string {}
function sodium_crypto_core_ristretto255_add($p, $q): string {}
function sodium_crypto_core_ristretto255_from_hash($s): string {}
function sodium_crypto_core_ristretto255_is_valid_point($s): bool {}
function sodium_crypto_core_ristretto255_random(): string {}
function sodium_crypto_core_ristretto255_scalar_add($x, $y): string {}
function sodium_crypto_core_ristretto255_scalar_complement($s): string {}
function sodium_crypto_core_ristretto255_scalar_invert($s): string {}
function sodium_crypto_core_ristretto255_scalar_mul($x, $y): string {}
function sodium_crypto_core_ristretto255_scalar_negate($s): string {}
function sodium_crypto_core_ristretto255_scalar_random(): string {}
function sodium_crypto_core_ristretto255_scalar_reduce($s): string {}
function sodium_crypto_core_ristretto255_scalar_sub($x, $y): string {}
function sodium_crypto_core_ristretto255_sub($p, $q): string {}
function sodium_crypto_generichash($message, $key, $length): string {}
function sodium_crypto_generichash_final(string &$state, $length): string {}
function sodium_crypto_generichash_init($key, $length): string {}
function sodium_crypto_generichash_keygen(): string {}
function sodium_crypto_generichash_update(string &$state, $message): true {}
function sodium_crypto_kdf_derive_from_key($subkey_length, $subkey_id, $context, $key): string {}
function sodium_crypto_kdf_keygen(): string {}
function sodium_crypto_kx_client_session_keys($client_key_pair, $server_key): array {}
function sodium_crypto_kx_keypair(): string {}
function sodium_crypto_kx_publickey($key_pair): string {}
function sodium_crypto_kx_secretkey($key_pair): string {}
function sodium_crypto_kx_seed_keypair($seed): string {}
function sodium_crypto_kx_server_session_keys($server_key_pair, $client_key): array {}
function sodium_crypto_pwhash($length, $password, $salt, $opslimit, $memlimit, $algo): string {}
function sodium_crypto_pwhash_scryptsalsa208sha256($length, $password, $salt, $opslimit, $memlimit): string {}
function sodium_crypto_pwhash_scryptsalsa208sha256_str($password, $opslimit, $memlimit): string {}
function sodium_crypto_pwhash_scryptsalsa208sha256_str_verify($hash, $password): bool {}
function sodium_crypto_pwhash_str($password, $opslimit, $memlimit): string {}
function sodium_crypto_pwhash_str_needs_rehash($password, $opslimit, $memlimit): bool {}
function sodium_crypto_pwhash_str_verify($hash, $password): bool {}
function sodium_crypto_scalarmult($n, $p): string {}
function sodium_crypto_scalarmult_base($secret_key): string {}
function sodium_crypto_scalarmult_ristretto255($n, $p): string {}
function sodium_crypto_scalarmult_ristretto255_base($n): string {}
function sodium_crypto_secretbox($message, $nonce, $key): string {}
function sodium_crypto_secretbox_keygen(): string {}
function sodium_crypto_secretbox_open($ciphertext, $nonce, $key): string|false {}
function sodium_crypto_secretstream_xchacha20poly1305_init_pull($header, $key): string {}
function sodium_crypto_secretstream_xchacha20poly1305_init_push($key): array {}
function sodium_crypto_secretstream_xchacha20poly1305_keygen(): string {}
function sodium_crypto_secretstream_xchacha20poly1305_pull(string &$state, $ciphertext, $additional_data): array|false {}
function sodium_crypto_secretstream_xchacha20poly1305_push(string &$state, $message, $additional_data, $tag): string {}
function sodium_crypto_secretstream_xchacha20poly1305_rekey(string &$state): void {}
function sodium_crypto_shorthash($message, $key): string {}
function sodium_crypto_shorthash_keygen(): string {}
function sodium_crypto_sign($message, $secret_key): string {}
function sodium_crypto_sign_detached($message, $secret_key): string {}
function sodium_crypto_sign_ed25519_pk_to_curve25519($public_key): string {}
function sodium_crypto_sign_ed25519_sk_to_curve25519($secret_key): string {}
function sodium_crypto_sign_keypair(): string {}
function sodium_crypto_sign_keypair_from_secretkey_and_publickey($secret_key, $public_key): string {}
function sodium_crypto_sign_open($signed_message, $public_key): string|false {}
function sodium_crypto_sign_publickey($key_pair): string {}
function sodium_crypto_sign_publickey_from_secretkey($secret_key): string {}
function sodium_crypto_sign_secretkey($key_pair): string {}
function sodium_crypto_sign_seed_keypair($seed): string {}
function sodium_crypto_sign_verify_detached($signature, $message, $public_key): bool {}
function sodium_crypto_stream($length, $nonce, $key): string {}
function sodium_crypto_stream_keygen(): string {}
function sodium_crypto_stream_xchacha20($length, $nonce, $key): string {}
function sodium_crypto_stream_xchacha20_keygen(): string {}
function sodium_crypto_stream_xchacha20_xor($message, $nonce, $key): string {}
function sodium_crypto_stream_xchacha20_xor_ic($message, $nonce, $counter, $key): string {}
function sodium_crypto_stream_xor($message, $nonce, $key): string {}
function sodium_hex2bin($string, $ignore): string {}
function sodium_increment(string &$string): void {}
function sodium_memcmp($string1, $string2): int {}
function sodium_memzero(string &$string): void {}
function sodium_pad($string, $block_size): string {}
function sodium_unpad($string, $block_size): string {}
function sort(array &$array, $flags): true {}
function soundex($string): string {}
function spl_autoload($class, $file_extensions): void {}
function spl_autoload_call($class): void {}
function spl_autoload_extensions($file_extensions): string {}
function spl_autoload_functions(): array {}
function spl_autoload_register(?callable $callback, $throw, $prepend): bool {}
function spl_autoload_unregister(callable $callback): bool {}
function spl_classes(): array {}
function spl_object_hash($object): string {}
function spl_object_id($object): int {}
function sprintf($format, ...$values): string {}
function sqrt($num): float {}
function srand($seed, $mode): void {}
function sscanf($string, $format, mixed &...$vars): array|int|null {}
function stat($filename): array|false {}
function str_contains($haystack, $needle): bool {}
function str_decrement($string): string {}
function str_ends_with($haystack, $needle): bool {}
function str_getcsv($string, $separator, $enclosure, $escape): array {}
function str_increment($string): string {}
function str_ireplace(array|string $search, array|string $replace, array|string $subject, &$count): array|string {}
function str_pad($string, $length, $pad_string, $pad_type): string {}
function str_repeat($string, $times): string {}
function str_replace(array|string $search, array|string $replace, array|string $subject, &$count): array|string {}
function str_rot13($string): string {}
function str_shuffle($string): string {}
function str_split($string, $length): array {}
function str_starts_with($haystack, $needle): bool {}
function str_word_count($string, $format, $characters): array|int {}
function strcasecmp($string1, $string2): int {}
function strchr($haystack, $needle, $before_needle): string|false {}
function strcmp($string1, $string2): int {}
function strcoll($string1, $string2): int {}
function strcspn($string, $characters, $offset, $length): int {}
function stream_bucket_append($brigade, StreamBucket $bucket): void {}
function stream_bucket_make_writeable($brigade): ?StreamBucket {}
function stream_bucket_new($stream, $buffer): StreamBucket {}
function stream_bucket_prepend($brigade, StreamBucket $bucket): void {}
function stream_context_create(?array $options, ?array $params) {}
function stream_context_get_default(?array $options) {}
function stream_context_get_options($stream_or_context): array {}
function stream_context_get_params($context): array {}
function stream_context_set_default(array $options) {}
function stream_context_set_option($context, array|string $wrapper_or_options, $option_name, $value): true {}
function stream_context_set_options($context, array $options): true {}
function stream_context_set_params($context, array $params): true {}
function stream_copy_to_stream($from, $to, $length, $offset): int|false {}
function stream_filter_append($stream, $filter_name, $mode, $params) {}
function stream_filter_prepend($stream, $filter_name, $mode, $params) {}
function stream_filter_register($filter_name, $class): bool {}
function stream_filter_remove($stream_filter): bool {}
function stream_get_contents($stream, $length, $offset): string|false {}
function stream_get_filters(): array {}
function stream_get_line($stream, $length, $ending): string|false {}
function stream_get_meta_data($stream): array {}
function stream_get_transports(): array {}
function stream_get_wrappers(): array {}
function stream_is_local($stream): bool {}
function stream_isatty($stream): bool {}
function stream_register_wrapper($protocol, $class, $flags): bool {}
function stream_resolve_include_path($filename): string|false {}
function stream_select(?array &$read, ?array &$write, ?array &$except, $seconds, $microseconds): int|false {}
function stream_set_blocking($stream, $enable): bool {}
function stream_set_chunk_size($stream, $size): int {}
function stream_set_read_buffer($stream, $size): int {}
function stream_set_timeout($stream, $seconds, $microseconds): bool {}
function stream_set_write_buffer($stream, $size): int {}
function stream_socket_accept($socket, $timeout, &$peer_name) {}
function stream_socket_client($address, &$error_code, &$error_message, $timeout, $flags, $context) {}
function stream_socket_enable_crypto($stream, $enable, $crypto_method, $session_stream): int|bool {}
function stream_socket_get_name($socket, $remote): string|false {}
function stream_socket_pair($domain, $type, $protocol): array|false {}
function stream_socket_recvfrom($socket, $length, $flags, &$address): string|false {}
function stream_socket_sendto($socket, $data, $flags, $address): int|false {}
function stream_socket_server($address, &$error_code, &$error_message, $flags, $context) {}
function stream_socket_shutdown($stream, $mode): bool {}
function stream_supports_lock($stream): bool {}
function stream_wrapper_register($protocol, $class, $flags): bool {}
function stream_wrapper_restore($protocol): bool {}
function stream_wrapper_unregister($protocol): bool {}
function strftime($format, $timestamp): string|false {}
function strip_tags($string, array|string|null $allowed_tags): string {}
function stripcslashes($string): string {}
function stripos($haystack, $needle, $offset): int|false {}
function stripslashes($string): string {}
function stristr($haystack, $needle, $before_needle): string|false {}
function strlen($string): int {}
function strnatcasecmp($string1, $string2): int {}
function strnatcmp($string1, $string2): int {}
function strncasecmp($string1, $string2, $length): int {}
function strncmp($string1, $string2, $length): int {}
function strpbrk($string, $characters): string|false {}
function strpos($haystack, $needle, $offset): int|false {}
function strptime($timestamp, $format): array|false {}
function strrchr($haystack, $needle, $before_needle): string|false {}
function strrev($string): string {}
function strripos($haystack, $needle, $offset): int|false {}
function strrpos($haystack, $needle, $offset): int|false {}
function strspn($string, $characters, $offset, $length): int {}
function strstr($haystack, $needle, $before_needle): string|false {}
function strtok($string, $token): string|false {}
function strtolower($string): string {}
function strtotime($datetime, $baseTimestamp): int|false {}
function strtoupper($string): string {}
function strtr($string, array|string $from, $to): string {}
function strval($value): string {}
function substr($string, $offset, $length): string {}
function substr_compare($haystack, $needle, $offset, $length, $case_insensitive): int {}
function substr_count($haystack, $needle, $offset, $length): int {}
function substr_replace(array|string $string, array|string $replace, array|int $offset, array|int|null $length): array|string {}
function symlink($target, $link): bool {}
function sys_get_temp_dir(): string {}
function sys_getloadavg(): array|false {}
function syslog($priority, $message): true {}
function system($command, &$result_code): string|false {}
function tan($num): float {}
function tanh($num): float {}
function tempnam($directory, $prefix): string|false {}
function textdomain($domain): string {}
function time(): int {}
function time_nanosleep($seconds, $nanoseconds): array|bool {}
function time_sleep_until($timestamp): bool {}
function timezone_abbreviations_list(): array {}
function timezone_identifiers_list($timezoneGroup, $countryCode): array {}
function timezone_location_get(DateTimeZone $object): array|false {}
function timezone_name_from_abbr($abbr, $utcOffset, $isDST): string|false {}
function timezone_name_get(DateTimeZone $object): string {}
function timezone_offset_get(DateTimeZone $object, DateTimeInterface $datetime): int {}
function timezone_open($timezone): DateTimeZone|false {}
function timezone_transitions_get(DateTimeZone $object, $timestampBegin, $timestampEnd): array|false {}
function timezone_version_get(): string {}
function tmpfile() {}
function token_get_all($code, $flags): array {}
function token_name($id): string {}
function touch($filename, $mtime, $atime): bool {}
function trait_exists($trait, $autoload): bool {}
function transliterator_create($id, $direction): ?Transliterator {}
function transliterator_create_from_rules($rules, $direction): ?Transliterator {}
function transliterator_create_inverse(Transliterator $transliterator): ?Transliterator {}
function transliterator_get_error_code(Transliterator $transliterator): int|false {}
function transliterator_get_error_message(Transliterator $transliterator): string|false {}
function transliterator_list_ids(): array|false {}
function transliterator_transliterate(Transliterator|string $transliterator, $string, $start, $end): string|false {}
function trigger_error($message, $error_level): true {}
function trim($string, $characters): string {}
/**
* @template T
* @param array<T> $array
* @param callable(T, T): int $callback */
function uasort(array &$array, callable $callback): true {}
function ucfirst($string): string {}
function ucwords($string, $separators): string {}
function uksort(array &$array, callable $callback): true {}
function umask($mask): int {}
function uniqid($prefix, $more_entropy): string {}
function unixtojd($timestamp): int|false {}
function unlink($filename, $context): bool {}
function unpack($format, $string, $offset): array|false {}
function unregister_tick_function(callable $callback): void {}
function unserialize($data, array $options): mixed {}
function urldecode($string): string {}
function urlencode($string): string {}
function user_error($message, $error_level): true {}
function usleep($microseconds): void {}
/**
* @template T
* @param array<T> $array
* @param callable(T, T): int $callback */
function usort(array &$array, callable $callback): true {}
function utf8_decode($string): string {}
function utf8_encode($string): string {}
function var_dump($value, ...$values): void {}
function var_export($value, $return): ?string {}
function version_compare($version1, $version2, $operator): int|bool {}
function vfprintf($stream, $format, array $values): int {}
function vprintf($format, array $values): int {}
function vsprintf($format, array $values): string {}
function wordwrap($string, $width, $break, $cut_long_words): string {}
function xml_error_string($error_code): ?string {}
function xml_get_current_byte_index(XMLParser $parser): int {}
function xml_get_current_column_number(XMLParser $parser): int {}
function xml_get_current_line_number(XMLParser $parser): int {}
function xml_get_error_code(XMLParser $parser): int {}
function xml_parse(XMLParser $parser, $data, $is_final): int {}
function xml_parse_into_struct(XMLParser $parser, $data, &$values, &$index): int|false {}
function xml_parser_create($encoding): XMLParser {}
function xml_parser_create_ns($encoding, $separator): XMLParser {}
function xml_parser_free(XMLParser $parser): bool {}
function xml_parser_get_option(XMLParser $parser, $option): string|int|bool {}
function xml_parser_set_option(XMLParser $parser, $option, $value): bool {}
function xml_set_character_data_handler(XMLParser $parser, callable|string|null $handler): true {}
function xml_set_default_handler(XMLParser $parser, callable|string|null $handler): true {}
function xml_set_element_handler(XMLParser $parser, callable|string|null $start_handler, callable|string|null $end_handler): true {}
function xml_set_end_namespace_decl_handler(XMLParser $parser, callable|string|null $handler): true {}
function xml_set_external_entity_ref_handler(XMLParser $parser, callable|string|null $handler): true {}
function xml_set_notation_decl_handler(XMLParser $parser, callable|string|null $handler): true {}
function xml_set_object(XMLParser $parser, $object): true {}
function xml_set_processing_instruction_handler(XMLParser $parser, callable|string|null $handler): true {}
function xml_set_start_namespace_decl_handler(XMLParser $parser, callable|string|null $handler): true {}
function xml_set_unparsed_entity_decl_handler(XMLParser $parser, callable|string|null $handler): true {}
function xmlwriter_end_attribute(XMLWriter $writer): bool {}
function xmlwriter_end_cdata(XMLWriter $writer): bool {}
function xmlwriter_end_comment(XMLWriter $writer): bool {}
function xmlwriter_end_document(XMLWriter $writer): bool {}
function xmlwriter_end_dtd(XMLWriter $writer): bool {}
function xmlwriter_end_dtd_attlist(XMLWriter $writer): bool {}
function xmlwriter_end_dtd_element(XMLWriter $writer): bool {}
function xmlwriter_end_dtd_entity(XMLWriter $writer): bool {}
function xmlwriter_end_element(XMLWriter $writer): bool {}
function xmlwriter_end_pi(XMLWriter $writer): bool {}
function xmlwriter_flush(XMLWriter $writer, $empty): string|int {}
function xmlwriter_full_end_element(XMLWriter $writer): bool {}
function xmlwriter_open_memory(): XMLWriter|false {}
function xmlwriter_open_uri($uri): XMLWriter|false {}
function xmlwriter_output_memory(XMLWriter $writer, $flush): string {}
function xmlwriter_set_indent(XMLWriter $writer, $enable): bool {}
function xmlwriter_set_indent_string(XMLWriter $writer, $indentation): bool {}
function xmlwriter_start_attribute(XMLWriter $writer, $name): bool {}
function xmlwriter_start_attribute_ns(XMLWriter $writer, $prefix, $name, $namespace): bool {}
function xmlwriter_start_cdata(XMLWriter $writer): bool {}
function xmlwriter_start_comment(XMLWriter $writer): bool {}
function xmlwriter_start_document(XMLWriter $writer, $version, $encoding, $standalone): bool {}
function xmlwriter_start_dtd(XMLWriter $writer, $qualifiedName, $publicId, $systemId): bool {}
function xmlwriter_start_dtd_attlist(XMLWriter $writer, $name): bool {}
function xmlwriter_start_dtd_element(XMLWriter $writer, $qualifiedName): bool {}
function xmlwriter_start_dtd_entity(XMLWriter $writer, $name, $isParam): bool {}
function xmlwriter_start_element(XMLWriter $writer, $name): bool {}
function xmlwriter_start_element_ns(XMLWriter $writer, $prefix, $name, $namespace): bool {}
function xmlwriter_start_pi(XMLWriter $writer, $target): bool {}
function xmlwriter_text(XMLWriter $writer, $content): bool {}
function xmlwriter_write_attribute(XMLWriter $writer, $name, $value): bool {}
function xmlwriter_write_attribute_ns(XMLWriter $writer, $prefix, $name, $namespace, $value): bool {}
function xmlwriter_write_cdata(XMLWriter $writer, $content): bool {}
function xmlwriter_write_comment(XMLWriter $writer, $content): bool {}
function xmlwriter_write_dtd(XMLWriter $writer, $name, $publicId, $systemId, $content): bool {}
function xmlwriter_write_dtd_attlist(XMLWriter $writer, $name, $content): bool {}
function xmlwriter_write_dtd_element(XMLWriter $writer, $name, $content): bool {}
function xmlwriter_write_dtd_entity(XMLWriter $writer, $name, $content, $isParam, $publicId, $systemId, $notationData): bool {}
function xmlwriter_write_element(XMLWriter $writer, $name, $content): bool {}
function xmlwriter_write_element_ns(XMLWriter $writer, $prefix, $name, $namespace, $content): bool {}
function xmlwriter_write_pi(XMLWriter $writer, $target, $content): bool {}
function xmlwriter_write_raw(XMLWriter $writer, $content): bool {}
function zend_version(): string {}
function zip_close($zip): void {}
function zip_entry_close($zip_entry): bool {}
function zip_entry_compressedsize($zip_entry): int|false {}
function zip_entry_compressionmethod($zip_entry): string|false {}
function zip_entry_filesize($zip_entry): int|false {}
function zip_entry_name($zip_entry): string|false {}
function zip_entry_open($zip_dp, $zip_entry, $mode): bool {}
function zip_entry_read($zip_entry, $len): string|false {}
function zip_open($filename) {}
function zip_read($zip) {}
function zlib_decode($data, $max_length): string|false {}
function zlib_encode($data, $encoding, $level): string|false {}
function zlib_get_coding_type(): string|false {}
class AddressInfo {

}
class AllowDynamicProperties {
function __construct();
}
class AppendIterator extends \IteratorIterator {
function __construct();
function append(Iterator $iterator): void;
function rewind(): void;
function valid(): bool;
function current(): mixed;
function next(): void;
function getIteratorIndex(): ?int;
function getArrayIterator(): ArrayIterator;
}
class ArgumentCountError extends \TypeError {

}
class ArithmeticError extends \Error {

}
/**
* @template TKey
* @template TValue */
interface ArrayAccess {
function offsetExists($offset): bool;
/**
* @return TValue */
function offsetGet($offset): mixed;
function offsetSet($offset, $value): void;
function offsetUnset($offset): void;
}
/**
* @template TKey
* @template TValue
* @implements Iterator<TKey, TValue>
* @implements ArrayAccess<TKey, TValue> */
class ArrayIterator implements \ArrayAccess, \Countable, \Iterator, \SeekableIterator, \Serializable {
const STD_PROP_LIST = 0;
const ARRAY_AS_PROPS = 0;
/**
* @param array<TKey, TValue> $array */
function __construct(object|array $array, $flags);
function offsetExists($key): bool;
/**
* @return TValue */
function offsetGet($key): mixed;
function offsetSet($key, $value): void;
function offsetUnset($key): void;
function append($value): void;
/**
* @return array<TKey, TValue> */
function getArrayCopy(): array;
function count(): int;
function getFlags(): int;
function setFlags($flags): void;
function asort($flags): true;
function ksort($flags): true;
function uasort(callable $callback): true;
function uksort(callable $callback): true;
function natsort(): true;
function natcasesort(): true;
function unserialize($data): void;
function serialize(): string;
function __serialize(): array;
function __unserialize(array $data): void;
function rewind(): void;
/**
* @return TValue */
function current(): mixed;
function key(): string|int|null;
function next(): void;
function valid(): bool;
function seek($offset): void;
function __debugInfo(): array;
}
/**
* @template TKey
* @template TValue
* @implements IteratorAggregate<TKey, TValue>
* @implements ArrayAccess<TKey, TValue> */
class ArrayObject implements \ArrayAccess, \Countable, \IteratorAggregate, \Serializable {
const STD_PROP_LIST = 0;
const ARRAY_AS_PROPS = 0;
/**
* @param array<TKey, TValue> $array */
function __construct(object|array $array, $flags, $iteratorClass);
function offsetExists($key): bool;
/**
* @return TValue */
function offsetGet($key): mixed;
function offsetSet($key, $value): void;
function offsetUnset($key): void;
function append($value): void;
/**
* @return array<TKey, TValue> */
function getArrayCopy(): array;
function count(): int;
function getFlags(): int;
function setFlags($flags): void;
function asort($flags): true;
function ksort($flags): true;
function uasort(callable $callback): true;
function uksort(callable $callback): true;
function natsort(): true;
function natcasesort(): true;
function unserialize($data): void;
function serialize(): string;
function __serialize(): array;
function __unserialize(array $data): void;
/**
* @return ArrayIterator<TKey, TValue> */
function getIterator(): Iterator;
function exchangeArray(object|array $array): array;
function setIteratorClass($iteratorClass): void;
function getIteratorClass(): string;
function __debugInfo(): array;
}
class AssertionError extends \Error {

}
class Attribute {
const TARGET_CLASS = 0;
const TARGET_FUNCTION = 0;
const TARGET_METHOD = 0;
const TARGET_PROPERTY = 0;
const TARGET_CLASS_CONSTANT = 0;
const TARGET_PARAMETER = 0;
const TARGET_ALL = 0;
const IS_REPEATABLE = 0;
public int $flags;
function __construct($flags);
}
/**
* @property-read int|string $value */
interface BackedEnum extends \UnitEnum {
static function from($value): static;
static function tryFrom($value): ?static;
}
class BadFunctionCallException extends \LogicException {

}
class BadMethodCallException extends \BadFunctionCallException {

}
class CURLFile {
public string $name;
public string $mime;
public string $postname;
function __construct($filename, $mime_type, $posted_filename);
function getFilename(): string;
function getMimeType(): string;
function getPostFilename(): string;
function setMimeType($mime_type): void;
function setPostFilename($posted_filename): void;
}
class CURLStringFile {
public string $data;
public string $postname;
public string $mime;
function __construct($data, $postname, $mime);
}
class CachingIterator extends \IteratorIterator implements \ArrayAccess, \Countable, \Stringable {
const CALL_TOSTRING = 0;
const CATCH_GET_CHILD = 0;
const TOSTRING_USE_KEY = 0;
const TOSTRING_USE_CURRENT = 0;
const TOSTRING_USE_INNER = 0;
const FULL_CACHE = 0;
function __construct(Iterator $iterator, $flags);
function rewind(): void;
function valid(): bool;
function next(): void;
function hasNext(): bool;
function __toString(): string;
function getFlags(): int;
function setFlags($flags): void;
function offsetGet($key): mixed;
function offsetSet($key, $value): void;
function offsetUnset($key): void;
function offsetExists($key): bool;
function getCache(): array;
function count(): int;
}
/**
* @template TKey
* @template TValue
* @template TIterator
* @extends FilterIterator<TKey, TValue, TIterator> */
class CallbackFilterIterator extends \FilterIterator implements \Iterator {
function __construct(Iterator $iterator, callable $callback);
function accept(): bool;
}
class ClosedGeneratorException extends \Exception {

}
class Closure {
/**
* @template TThis
* @template T of callable
* @param T $closure
* @param TThis $newThis
* @param-closure-this TThis $closure
* @return T */
static function bind(Closure $closure, $newThis, $newScope): ?Closure;
function bindTo($newThis, $newScope): ?Closure;
function call($newThis, ...$args): mixed;
/**
* @template T of callable
* @param T $callback
* @return T */
static function fromCallable(callable $callback): Closure;
function __invoke();
}
class Collator {
const DEFAULT_VALUE = 0;
const PRIMARY = 0;
const SECONDARY = 0;
const TERTIARY = 0;
const DEFAULT_STRENGTH = 0;
const QUATERNARY = 0;
const IDENTICAL = 0;
const OFF = 0;
const ON = 0;
const SHIFTED = 0;
const NON_IGNORABLE = 0;
const LOWER_FIRST = 0;
const UPPER_FIRST = 0;
const FRENCH_COLLATION = 0;
const ALTERNATE_HANDLING = 0;
const CASE_FIRST = 0;
const CASE_LEVEL = 0;
const NORMALIZATION_MODE = 0;
const STRENGTH = 0;
const HIRAGANA_QUATERNARY_MODE = 0;
const NUMERIC_COLLATION = 0;
const SORT_REGULAR = 0;
const SORT_STRING = 0;
const SORT_NUMERIC = 0;
function __construct($locale);
static function create($locale): ?Collator;
function compare($string1, $string2): int|false;
function sort(array &$array, $flags): bool;
function sortWithSortKeys(array &$array): bool;
function asort(array &$array, $flags): bool;
function getAttribute($attribute): int|false;
function setAttribute($attribute, $value): bool;
function getStrength(): int;
function setStrength($strength): true;
function getLocale($type): string|false;
function getErrorCode(): int|false;
function getErrorMessage(): string|false;
function getSortKey($string): string|false;
}
class CompileError extends \Error {

}
interface Countable {
function count(): int;
}
class CurlHandle {

}
class CurlMultiHandle {

}
class CurlShareHandle {

}
class DOMAttr extends \DOMNode {
public string $name;
public bool $specified;
public string $value;
public ?DOMElement $ownerElement;
public mixed $schemaTypeInfo;
function __construct($name, $value);
function isId(): bool;
}
class DOMCdataSection extends \DOMText {
function __construct($data);
}
class DOMCharacterData extends \DOMNode implements \DOMChildNode {
public string $data;
public int $length;
public ?DOMElement $previousElementSibling;
public ?DOMElement $nextElementSibling;
function appendData($data): true;
function substringData($offset, $count);
function insertData($offset, $data): bool;
function deleteData($offset, $count): bool;
function replaceData($offset, $count, $data): bool;
function replaceWith(...$nodes): void;
function remove(): void;
function before(...$nodes): void;
function after(...$nodes): void;
}
interface DOMChildNode {
function remove(): void;
function before(...$nodes): void;
function after(...$nodes): void;
function replaceWith(...$nodes): void;
}
class DOMComment extends \DOMCharacterData {
function __construct($data);
}
class DOMDocument extends \DOMNode implements \DOMParentNode {
public ?DOMDocumentType $doctype;
public DOMImplementation $implementation;
public ?DOMElement $documentElement;
public ?string $actualEncoding;
public ?string $encoding;
public ?string $xmlEncoding;
public bool $standalone;
public bool $xmlStandalone;
public ?string $version;
public ?string $xmlVersion;
public bool $strictErrorChecking;
public ?string $documentURI;
public mixed $config;
public bool $formatOutput;
public bool $validateOnParse;
public bool $resolveExternals;
public bool $preserveWhiteSpace;
public bool $recover;
public bool $substituteEntities;
public ?DOMElement $firstElementChild;
public ?DOMElement $lastElementChild;
public int $childElementCount;
function __construct($version, $encoding);
function createAttribute($localName);
function createAttributeNS($namespace, $qualifiedName);
function createCDATASection($data);
function createComment($data): DOMComment;
function createDocumentFragment(): DOMDocumentFragment;
function createElement($localName, $value);
function createElementNS($namespace, $qualifiedName, $value);
function createEntityReference($name);
function createProcessingInstruction($target, $data);
function createTextNode($data): DOMText;
function getElementById($elementId): ?DOMElement;
function getElementsByTagName($qualifiedName): DOMNodeList;
function getElementsByTagNameNS($namespace, $localName): DOMNodeList;
function importNode(DOMNode $node, $deep);
function load($filename, $options): bool;
function loadXML($source, $options): bool;
function normalizeDocument(): void;
function registerNodeClass($baseClass, $extendedClass): true;
function save($filename, $options): int|false;
function loadHTML($source, $options): bool;
function loadHTMLFile($filename, $options): bool;
function saveHTML(?DOMNode $node): string|false;
function saveHTMLFile($filename): int|false;
function saveXML(?DOMNode $node, $options): string|false;
function schemaValidate($filename, $flags): bool;
function schemaValidateSource($source, $flags): bool;
function relaxNGValidate($filename): bool;
function relaxNGValidateSource($source): bool;
function validate(): bool;
function xinclude($options): int|false;
function adoptNode(DOMNode $node): DOMNode|false;
function append(...$nodes): void;
function prepend(...$nodes): void;
function replaceChildren(...$nodes): void;
}
class DOMDocumentFragment extends \DOMNode implements \DOMParentNode {
public ?DOMElement $firstElementChild;
public ?DOMElement $lastElementChild;
public int $childElementCount;
function __construct();
function appendXML($data): bool;
function append(...$nodes): void;
function prepend(...$nodes): void;
function replaceChildren(...$nodes): void;
}
class DOMDocumentType extends \DOMNode {
public string $name;
public DOMNamedNodeMap $entities;
public DOMNamedNodeMap $notations;
public string $publicId;
public string $systemId;
public ?string $internalSubset;
}
class DOMElement extends \DOMNode implements \DOMChildNode, \DOMParentNode {
public string $tagName;
public string $className;
public string $id;
public mixed $schemaTypeInfo;
public ?DOMElement $firstElementChild;
public ?DOMElement $lastElementChild;
public int $childElementCount;
public ?DOMElement $previousElementSibling;
public ?DOMElement $nextElementSibling;
function __construct($qualifiedName, $value, $namespace);
function getAttribute($qualifiedName): string;
function getAttributeNames(): array;
function getAttributeNS($namespace, $localName): string;
function getAttributeNode($qualifiedName);
function getAttributeNodeNS($namespace, $localName);
function getElementsByTagName($qualifiedName): DOMNodeList;
function getElementsByTagNameNS($namespace, $localName): DOMNodeList;
function hasAttribute($qualifiedName): bool;
function hasAttributeNS($namespace, $localName): bool;
function removeAttribute($qualifiedName): bool;
function removeAttributeNS($namespace, $localName): void;
function removeAttributeNode(DOMAttr $attr);
function setAttribute($qualifiedName, $value);
function setAttributeNS($namespace, $qualifiedName, $value): void;
function setAttributeNode(DOMAttr $attr);
function setAttributeNodeNS(DOMAttr $attr);
function setIdAttribute($qualifiedName, $isId): void;
function setIdAttributeNS($namespace, $qualifiedName, $isId): void;
function setIdAttributeNode(DOMAttr $attr, $isId): void;
function toggleAttribute($qualifiedName, $force): bool;
function remove(): void;
function before(...$nodes): void;
function after(...$nodes): void;
function replaceWith(...$nodes): void;
function append(...$nodes): void;
function prepend(...$nodes): void;
function replaceChildren(...$nodes): void;
function insertAdjacentElement($where, DOMElement $element): ?DOMElement;
function insertAdjacentText($where, $data): void;
}
class DOMEntity extends \DOMNode {
public ?string $publicId;
public ?string $systemId;
public ?string $notationName;
public ?string $actualEncoding;
public ?string $encoding;
public ?string $version;
}
class DOMEntityReference extends \DOMNode {
function __construct($name);
}
class DOMException extends \Exception {
public $code;
}
class DOMImplementation {
function hasFeature($feature, $version): bool;
function createDocumentType($qualifiedName, $publicId, $systemId);
function createDocument($namespace, $qualifiedName, ?DOMDocumentType $doctype): DOMDocument;
}
class DOMNameSpaceNode {
public string $nodeName;
public ?string $nodeValue;
public int $nodeType;
public string $prefix;
public ?string $localName;
public ?string $namespaceURI;
public bool $isConnected;
public ?DOMDocument $ownerDocument;
public ?DOMNode $parentNode;
public ?DOMElement $parentElement;
function __sleep(): array;
function __wakeup(): void;
}
class DOMNamedNodeMap implements \Countable, \IteratorAggregate {
public int $length;
function getNamedItem($qualifiedName): ?DOMNode;
function getNamedItemNS($namespace, $localName): ?DOMNode;
function item($index): ?DOMNode;
function count(): int;
function getIterator(): Iterator;
}
class DOMNode {
const DOCUMENT_POSITION_DISCONNECTED = 0;
const DOCUMENT_POSITION_PRECEDING = 0;
const DOCUMENT_POSITION_FOLLOWING = 0;
const DOCUMENT_POSITION_CONTAINS = 0;
const DOCUMENT_POSITION_CONTAINED_BY = 0;
const DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC = 0;
public string $nodeName;
public ?string $nodeValue;
public int $nodeType;
public ?DOMNode $parentNode;
public ?DOMElement $parentElement;
public DOMNodeList $childNodes;
public ?DOMNode $firstChild;
public ?DOMNode $lastChild;
public ?DOMNode $previousSibling;
public ?DOMNode $nextSibling;
public ?DOMNamedNodeMap $attributes;
public bool $isConnected;
public ?DOMDocument $ownerDocument;
public ?string $namespaceURI;
public string $prefix;
public ?string $localName;
public ?string $baseURI;
public string $textContent;
function appendChild(DOMNode $node);
function C14N($exclusive, $withComments, ?array $xpath, ?array $nsPrefixes): string|false;
function C14NFile($uri, $exclusive, $withComments, ?array $xpath, ?array $nsPrefixes): int|false;
function cloneNode($deep);
function getLineNo(): int;
function getNodePath(): ?string;
function hasAttributes(): bool;
function hasChildNodes(): bool;
function insertBefore(DOMNode $node, ?DOMNode $child);
function isDefaultNamespace($namespace): bool;
function isSameNode(DOMNode $otherNode): bool;
function isEqualNode(?DOMNode $otherNode): bool;
function isSupported($feature, $version): bool;
function lookupNamespaceURI($prefix): ?string;
function lookupPrefix($namespace): ?string;
function normalize(): void;
function removeChild(DOMNode $child);
function replaceChild(DOMNode $node, DOMNode $child);
function contains(DOMNode|DOMNameSpaceNode|null $other): bool;
function getRootNode(?array $options): DOMNode;
function compareDocumentPosition(DOMNode $other): int;
function __sleep(): array;
function __wakeup(): void;
}
/**
* @template TKey
* @template TNode of DOMNode
* @implements IteratorAggregate<TKey, TNode> */
class DOMNodeList implements \Countable, \IteratorAggregate {
public int $length;
function count(): int;
function getIterator(): Iterator;
function item($index);
}
class DOMNotation extends \DOMNode {
public string $publicId;
public string $systemId;
}
interface DOMParentNode {
function append(...$nodes): void;
function prepend(...$nodes): void;
function replaceChildren(...$nodes): void;
}
class DOMProcessingInstruction extends \DOMNode {
public string $target;
public string $data;
function __construct($name, $value);
}
class DOMText extends \DOMCharacterData {
public string $wholeText;
function __construct($data);
function isWhitespaceInElementContent(): bool;
function isElementContentWhitespace(): bool;
function splitText($offset);
}
class DOMXPath {
public DOMDocument $document;
public bool $registerNodeNamespaces;
function __construct(DOMDocument $document, $registerNodeNS);
function evaluate($expression, ?DOMNode $contextNode, $registerNodeNS): mixed;
function query($expression, ?DOMNode $contextNode, $registerNodeNS): mixed;
function registerNamespace($prefix, $namespace): bool;
function registerPhpFunctions(array|string|null $restrict): void;
function registerPhpFunctionNS($namespaceURI, $name, callable $callable): void;
static function quote($str): string;
}
class DateError extends \Error {

}
class DateException extends \Exception {

}
class DateInterval {
function __construct($duration);
static function createFromDateString($datetime): DateInterval;
function format($format): string;
function __serialize(): array;
function __unserialize(array $data): void;
function __wakeup(): void;
static function __set_state(array $array): DateInterval;
}
class DateInvalidOperationException extends \DateException {

}
class DateInvalidTimeZoneException extends \DateException {

}
class DateMalformedIntervalStringException extends \DateException {

}
class DateMalformedPeriodStringException extends \DateException {

}
class DateMalformedStringException extends \DateException {

}
class DateObjectError extends \DateError {

}
class DatePeriod implements \IteratorAggregate {
const EXCLUDE_START_DATE = 0;
const INCLUDE_END_DATE = 0;
public ?DateTimeInterface $start;
public ?DateTimeInterface $current;
public ?DateTimeInterface $end;
public ?DateInterval $interval;
public int $recurrences;
public bool $include_start_date;
public bool $include_end_date;
static function createFromISO8601String($specification, $options): static;
function __construct($start, $interval, $end, $options);
function getStartDate(): DateTimeInterface;
function getEndDate(): ?DateTimeInterface;
function getDateInterval(): DateInterval;
function getRecurrences(): ?int;
function __serialize(): array;
function __unserialize(array $data): void;
function __wakeup(): void;
static function __set_state(array $array): DatePeriod;
function getIterator(): Iterator;
}
class DateRangeError extends \DateError {

}
class DateTime implements \DateTimeInterface {
function __construct($datetime, ?DateTimeZone $timezone);
function __serialize(): array;
function __unserialize(array $data): void;
function __wakeup(): void;
static function __set_state(array $array): DateTime;
static function createFromImmutable(DateTimeImmutable $object): static;
static function createFromInterface(DateTimeInterface $object): DateTime;
static function createFromFormat($format, $datetime, ?DateTimeZone $timezone): DateTime|false;
static function createFromTimestamp($timestamp): static;
static function getLastErrors(): array|false;
function format($format): string;
function modify($modifier): DateTime;
function add(DateInterval $interval): DateTime;
function sub(DateInterval $interval): DateTime;
function getTimezone(): DateTimeZone|false;
function setTimezone(DateTimeZone $timezone): DateTime;
function getOffset(): int;
function getMicrosecond(): int;
function setTime($hour, $minute, $second, $microsecond): DateTime;
function setDate($year, $month, $day): DateTime;
function setISODate($year, $week, $dayOfWeek): DateTime;
function setTimestamp($timestamp): DateTime;
function setMicrosecond($microsecond): static;
function getTimestamp(): int;
function diff(DateTimeInterface $targetObject, $absolute): DateInterval;
}
class DateTimeImmutable implements \DateTimeInterface {
function __construct($datetime, ?DateTimeZone $timezone);
function __serialize(): array;
function __unserialize(array $data): void;
function __wakeup(): void;
static function __set_state(array $array): DateTimeImmutable;
static function createFromFormat($format, $datetime, ?DateTimeZone $timezone): DateTimeImmutable|false;
static function createFromTimestamp($timestamp): static;
static function getLastErrors(): array|false;
function format($format): string;
function getTimezone(): DateTimeZone|false;
function getOffset(): int;
function getTimestamp(): int;
function getMicrosecond(): int;
function diff(DateTimeInterface $targetObject, $absolute): DateInterval;
function modify($modifier): DateTimeImmutable;
function add(DateInterval $interval): DateTimeImmutable;
function sub(DateInterval $interval): DateTimeImmutable;
function setTimezone(DateTimeZone $timezone): DateTimeImmutable;
function setTime($hour, $minute, $second, $microsecond): DateTimeImmutable;
function setDate($year, $month, $day): DateTimeImmutable;
function setISODate($year, $week, $dayOfWeek): DateTimeImmutable;
function setTimestamp($timestamp): DateTimeImmutable;
function setMicrosecond($microsecond): static;
static function createFromMutable(DateTime $object): static;
static function createFromInterface(DateTimeInterface $object): DateTimeImmutable;
}
interface DateTimeInterface {
const ATOM = 0;
const COOKIE = 0;
const ISO8601 = 0;
const ISO8601_EXPANDED = 0;
const RFC822 = 0;
const RFC850 = 0;
const RFC1036 = 0;
const RFC1123 = 0;
const RFC7231 = 0;
const RFC2822 = 0;
const RFC3339 = 0;
const RFC3339_EXTENDED = 0;
const RSS = 0;
const W3C = 0;
function format($format): string;
function getTimezone(): DateTimeZone|false;
function getOffset(): int;
function getTimestamp(): int;
function getMicrosecond(): int;
function diff(DateTimeInterface $targetObject, $absolute): DateInterval;
function __wakeup(): void;
function __serialize(): array;
function __unserialize(array $data): void;
}
class DateTimeZone {
const AFRICA = 0;
const AMERICA = 0;
const ANTARCTICA = 0;
const ARCTIC = 0;
const ASIA = 0;
const ATLANTIC = 0;
const AUSTRALIA = 0;
const EUROPE = 0;
const INDIAN = 0;
const PACIFIC = 0;
const UTC = 0;
const ALL = 0;
const ALL_WITH_BC = 0;
const PER_COUNTRY = 0;
function __construct($timezone);
function getName(): string;
function getOffset(DateTimeInterface $datetime): int;
function getTransitions($timestampBegin, $timestampEnd): array|false;
function getLocation(): array|false;
static function listAbbreviations(): array;
static function listIdentifiers($timezoneGroup, $countryCode): array;
function __serialize(): array;
function __unserialize(array $data): void;
function __wakeup(): void;
static function __set_state(array $array): DateTimeZone;
}
class DeflateContext {

}
class Deprecated {
public ?string $message;
public ?string $since;
function __construct($message, $since);
}
class Directory {
public string $path;
public mixed $handle;
function close(): void;
function rewind(): void;
function read(): string|false;
}
class DirectoryIterator extends \SplFileInfo implements \SeekableIterator {
function __construct($directory);
function getFilename(): string;
function getExtension(): string;
function getBasename($suffix): string;
function isDot(): bool;
function rewind(): void;
function valid(): bool;
function key(): mixed;
function current(): mixed;
function next(): void;
function seek($offset): void;
function __toString(): string;
}
class DivisionByZeroError extends \ArithmeticError {

}
class DomainException extends \LogicException {

}
class EmptyIterator implements \Iterator {
function current(): never;
function next(): void;
function key(): never;
function valid(): false;
function rewind(): void;
}
class Error implements \Throwable {
public $message;
public $code;
public string $file;
public int $line;
function __construct($message, $code, ?Throwable $previous);
function __wakeup(): void;
function getMessage(): string;
function getCode();
function getFile(): string;
function getLine(): int;
function getTrace(): array;
function getPrevious(): ?Throwable;
function getTraceAsString(): string;
function __toString(): string;
}
class ErrorException extends \Exception {
public int $severity;
function __construct($message, $code, $severity, $filename, $line, ?Throwable $previous);
function getSeverity(): int;
}
class Exception implements \Throwable {
public $message;
public $code;
public string $file;
public int $line;
function __construct($message, $code, ?Throwable $previous);
function __wakeup(): void;
function getMessage(): string;
function getCode();
function getFile(): string;
function getLine(): int;
function getTrace(): array;
function getPrevious(): ?Throwable;
function getTraceAsString(): string;
function __toString(): string;
}
class FFI {
const __BIGGEST_ALIGNMENT__ = 0;
static function cdef($code, $lib): FFI;
static function load($filename): ?FFI;
static function scope($name): FFI;
static function new(FFI\CType|string $type, $owned, $persistent): FFI\CData;
static function free(FFI\CData &$ptr): void;
static function cast(FFI\CType|string $type, &$ptr): FFI\CData;
static function type($type): FFI\CType;
static function typeof(FFI\CData &$ptr): FFI\CType;
static function arrayType(FFI\CType $type, array $dimensions): FFI\CType;
static function addr(FFI\CData &$ptr): FFI\CData;
static function sizeof(FFI\CData|FFI\CType &$ptr): int;
static function alignof(FFI\CData|FFI\CType &$ptr): int;
static function memcpy(FFI\CData &$to, &$from, $size): void;
static function memcmp(&$ptr1, &$ptr2, $size): int;
static function memset(FFI\CData &$ptr, $value, $size): void;
static function string(FFI\CData &$ptr, $size): string;
static function isNull(FFI\CData &$ptr): bool;
}
class Fiber {
function __construct(callable $callback);
function start(...$args): mixed;
function resume($value): mixed;
function throw(Throwable $exception): mixed;
function isStarted(): bool;
function isSuspended(): bool;
function isRunning(): bool;
function isTerminated(): bool;
function getReturn(): mixed;
static function getCurrent(): ?Fiber;
static function suspend($value): mixed;
}
class FiberError extends \Error {
function __construct();
}
class FilesystemIterator extends \DirectoryIterator {
const CURRENT_MODE_MASK = 0;
const CURRENT_AS_PATHNAME = 0;
const CURRENT_AS_FILEINFO = 0;
const CURRENT_AS_SELF = 0;
const KEY_MODE_MASK = 0;
const KEY_AS_PATHNAME = 0;
const FOLLOW_SYMLINKS = 0;
const KEY_AS_FILENAME = 0;
const NEW_CURRENT_AND_KEY = 0;
const OTHER_MODE_MASK = 0;
const SKIP_DOTS = 0;
const UNIX_PATHS = 0;
function __construct($directory, $flags);
function rewind(): void;
function key(): string;
function current(): SplFileInfo|FilesystemIterator|string;
function getFlags(): int;
function setFlags($flags): void;
}
/**
* @template TKey
* @template TValue
* @template TIterator
* @extends IteratorIterator<TKey, TValue, TIterator> */
class FilterIterator extends \IteratorIterator implements \Iterator {
function accept(): bool;
function __construct(Iterator $iterator);
function rewind(): void;
function next(): void;
}
class GdFont {

}
class GdImage {

}
/**
* @template TKey
* @template TValue
* @template TSend
* @template TReturn
* @implements Iterator<TKey, TValue> */
class Generator implements \Iterator {
function rewind(): void;
function valid(): bool;
/**
* @return TValue */
function current(): mixed;
function key(): mixed;
function next(): void;
function send($value): mixed;
function throw(Throwable $exception): mixed;
/**
* @return TReturn */
function getReturn(): mixed;
function __debugInfo(): array;
}
class GlobIterator extends \FilesystemIterator implements \Countable {
function __construct($pattern, $flags);
function count(): int;
}
class HashContext {
function __serialize(): array;
function __unserialize(array $data): void;
function __debugInfo(): array;
}
class InfiniteIterator extends \IteratorIterator {
function __construct(Iterator $iterator);
function next(): void;
}
class InflateContext {

}
class InternalIterator implements \Iterator {
function current(): mixed;
function key(): mixed;
function next(): void;
function valid(): bool;
function rewind(): void;
}
class IntlBreakIterator implements \IteratorAggregate {
const DONE = 0;
const WORD_NONE = 0;
const WORD_NONE_LIMIT = 0;
const WORD_NUMBER = 0;
const WORD_NUMBER_LIMIT = 0;
const WORD_LETTER = 0;
const WORD_LETTER_LIMIT = 0;
const WORD_KANA = 0;
const WORD_KANA_LIMIT = 0;
const WORD_IDEO = 0;
const WORD_IDEO_LIMIT = 0;
const LINE_SOFT = 0;
const LINE_SOFT_LIMIT = 0;
const LINE_HARD = 0;
const LINE_HARD_LIMIT = 0;
const SENTENCE_TERM = 0;
const SENTENCE_TERM_LIMIT = 0;
const SENTENCE_SEP = 0;
const SENTENCE_SEP_LIMIT = 0;
static function createCharacterInstance($locale): ?IntlBreakIterator;
static function createCodePointInstance(): IntlCodePointBreakIterator;
static function createLineInstance($locale): ?IntlBreakIterator;
static function createSentenceInstance($locale): ?IntlBreakIterator;
static function createTitleInstance($locale): ?IntlBreakIterator;
static function createWordInstance($locale): ?IntlBreakIterator;
function current(): int;
function first(): int;
function following($offset): int;
function getErrorCode(): int;
function getErrorMessage(): string;
function getLocale($type): string|false;
function getPartsIterator($type): IntlPartsIterator;
function getText(): ?string;
function isBoundary($offset): bool;
function last(): int;
function next($offset): int;
function preceding($offset): int;
function previous(): int;
function setText($text): bool;
function getIterator(): Iterator;
}
class IntlCalendar {
const FIELD_ERA = 0;
const FIELD_YEAR = 0;
const FIELD_MONTH = 0;
const FIELD_WEEK_OF_YEAR = 0;
const FIELD_WEEK_OF_MONTH = 0;
const FIELD_DATE = 0;
const FIELD_DAY_OF_YEAR = 0;
const FIELD_DAY_OF_WEEK = 0;
const FIELD_DAY_OF_WEEK_IN_MONTH = 0;
const FIELD_AM_PM = 0;
const FIELD_HOUR = 0;
const FIELD_HOUR_OF_DAY = 0;
const FIELD_MINUTE = 0;
const FIELD_SECOND = 0;
const FIELD_MILLISECOND = 0;
const FIELD_ZONE_OFFSET = 0;
const FIELD_DST_OFFSET = 0;
const FIELD_YEAR_WOY = 0;
const FIELD_DOW_LOCAL = 0;
const FIELD_EXTENDED_YEAR = 0;
const FIELD_JULIAN_DAY = 0;
const FIELD_MILLISECONDS_IN_DAY = 0;
const FIELD_IS_LEAP_MONTH = 0;
const FIELD_FIELD_COUNT = 0;
const FIELD_DAY_OF_MONTH = 0;
const DOW_SUNDAY = 0;
const DOW_MONDAY = 0;
const DOW_TUESDAY = 0;
const DOW_WEDNESDAY = 0;
const DOW_THURSDAY = 0;
const DOW_FRIDAY = 0;
const DOW_SATURDAY = 0;
const DOW_TYPE_WEEKDAY = 0;
const DOW_TYPE_WEEKEND = 0;
const DOW_TYPE_WEEKEND_OFFSET = 0;
const DOW_TYPE_WEEKEND_CEASE = 0;
const WALLTIME_FIRST = 0;
const WALLTIME_LAST = 0;
const WALLTIME_NEXT_VALID = 0;
static function createInstance($timezone, $locale): ?IntlCalendar;
function equals(IntlCalendar $other): bool;
function fieldDifference($timestamp, $field): int|false;
function add($field, $value): bool;
function after(IntlCalendar $other): bool;
function before(IntlCalendar $other): bool;
function clear($field): true;
static function fromDateTime(DateTime|string $datetime, $locale): ?IntlCalendar;
function get($field): int|false;
function getActualMaximum($field): int|false;
function getActualMinimum($field): int|false;
static function getAvailableLocales(): array;
function getDayOfWeekType($dayOfWeek): int|false;
function getErrorCode(): int|false;
function getErrorMessage(): string|false;
function getFirstDayOfWeek(): int|false;
function getGreatestMinimum($field): int|false;
static function getKeywordValuesForLocale($keyword, $locale, $onlyCommon): IntlIterator|false;
function getLeastMaximum($field): int|false;
function getLocale($type): string|false;
function getMaximum($field): int|false;
function getMinimalDaysInFirstWeek(): int|false;
function setMinimalDaysInFirstWeek($days): true;
function getMinimum($field): int|false;
static function getNow(): float;
function getRepeatedWallTimeOption(): int;
function getSkippedWallTimeOption(): int;
function getTime(): float|false;
function getTimeZone(): IntlTimeZone|false;
function getType(): string;
function getWeekendTransition($dayOfWeek): int|false;
function inDaylightTime(): bool;
function isEquivalentTo(IntlCalendar $other): bool;
function isLenient(): bool;
function isWeekend($timestamp): bool;
function roll($field, $value): bool;
function isSet($field): bool;
function set($year, $month, $dayOfMonth, $hour, $minute, $second): true;
function setDate($year, $month, $dayOfMonth): void;
function setDateTime($year, $month, $dayOfMonth, $hour, $minute, $second): void;
function setFirstDayOfWeek($dayOfWeek): true;
function setLenient($lenient): true;
function setRepeatedWallTimeOption($option): true;
function setSkippedWallTimeOption($option): true;
function setTime($timestamp): bool;
function setTimeZone($timezone): bool;
function toDateTime(): DateTime|false;
}
class IntlChar {
const UNICODE_VERSION = 0;
const CODEPOINT_MIN = 0;
const CODEPOINT_MAX = 0;
const NO_NUMERIC_VALUE = 0;
const PROPERTY_ALPHABETIC = 0;
const PROPERTY_BINARY_START = 0;
const PROPERTY_ASCII_HEX_DIGIT = 0;
const PROPERTY_BIDI_CONTROL = 0;
const PROPERTY_BIDI_MIRRORED = 0;
const PROPERTY_DASH = 0;
const PROPERTY_DEFAULT_IGNORABLE_CODE_POINT = 0;
const PROPERTY_DEPRECATED = 0;
const PROPERTY_DIACRITIC = 0;
const PROPERTY_EXTENDER = 0;
const PROPERTY_FULL_COMPOSITION_EXCLUSION = 0;
const PROPERTY_GRAPHEME_BASE = 0;
const PROPERTY_GRAPHEME_EXTEND = 0;
const PROPERTY_GRAPHEME_LINK = 0;
const PROPERTY_HEX_DIGIT = 0;
const PROPERTY_HYPHEN = 0;
const PROPERTY_ID_CONTINUE = 0;
const PROPERTY_ID_START = 0;
const PROPERTY_IDEOGRAPHIC = 0;
const PROPERTY_IDS_BINARY_OPERATOR = 0;
const PROPERTY_IDS_TRINARY_OPERATOR = 0;
const PROPERTY_IDS_UNARY_OPERATOR = 0;
const PROPERTY_ID_COMPAT_MATH_START = 0;
const PROPERTY_ID_COMPAT_MATH_CONTINUE = 0;
const PROPERTY_JOIN_CONTROL = 0;
const PROPERTY_LOGICAL_ORDER_EXCEPTION = 0;
const PROPERTY_LOWERCASE = 0;
const PROPERTY_MATH = 0;
const PROPERTY_NONCHARACTER_CODE_POINT = 0;
const PROPERTY_QUOTATION_MARK = 0;
const PROPERTY_RADICAL = 0;
const PROPERTY_SOFT_DOTTED = 0;
const PROPERTY_TERMINAL_PUNCTUATION = 0;
const PROPERTY_UNIFIED_IDEOGRAPH = 0;
const PROPERTY_UPPERCASE = 0;
const PROPERTY_WHITE_SPACE = 0;
const PROPERTY_XID_CONTINUE = 0;
const PROPERTY_XID_START = 0;
const PROPERTY_CASE_SENSITIVE = 0;
const PROPERTY_S_TERM = 0;
const PROPERTY_VARIATION_SELECTOR = 0;
const PROPERTY_NFD_INERT = 0;
const PROPERTY_NFKD_INERT = 0;
const PROPERTY_NFC_INERT = 0;
const PROPERTY_NFKC_INERT = 0;
const PROPERTY_SEGMENT_STARTER = 0;
const PROPERTY_PATTERN_SYNTAX = 0;
const PROPERTY_PATTERN_WHITE_SPACE = 0;
const PROPERTY_POSIX_ALNUM = 0;
const PROPERTY_POSIX_BLANK = 0;
const PROPERTY_POSIX_GRAPH = 0;
const PROPERTY_POSIX_PRINT = 0;
const PROPERTY_POSIX_XDIGIT = 0;
const PROPERTY_CASED = 0;
const PROPERTY_CASE_IGNORABLE = 0;
const PROPERTY_CHANGES_WHEN_LOWERCASED = 0;
const PROPERTY_CHANGES_WHEN_UPPERCASED = 0;
const PROPERTY_CHANGES_WHEN_TITLECASED = 0;
const PROPERTY_CHANGES_WHEN_CASEFOLDED = 0;
const PROPERTY_CHANGES_WHEN_CASEMAPPED = 0;
const PROPERTY_CHANGES_WHEN_NFKC_CASEFOLDED = 0;
const PROPERTY_BINARY_LIMIT = 0;
const PROPERTY_BIDI_CLASS = 0;
const PROPERTY_INT_START = 0;
const PROPERTY_BLOCK = 0;
const PROPERTY_CANONICAL_COMBINING_CLASS = 0;
const PROPERTY_DECOMPOSITION_TYPE = 0;
const PROPERTY_EAST_ASIAN_WIDTH = 0;
const PROPERTY_GENERAL_CATEGORY = 0;
const PROPERTY_JOINING_GROUP = 0;
const PROPERTY_JOINING_TYPE = 0;
const PROPERTY_LINE_BREAK = 0;
const PROPERTY_NUMERIC_TYPE = 0;
const PROPERTY_SCRIPT = 0;
const PROPERTY_HANGUL_SYLLABLE_TYPE = 0;
const PROPERTY_NFD_QUICK_CHECK = 0;
const PROPERTY_NFKD_QUICK_CHECK = 0;
const PROPERTY_NFC_QUICK_CHECK = 0;
const PROPERTY_NFKC_QUICK_CHECK = 0;
const PROPERTY_LEAD_CANONICAL_COMBINING_CLASS = 0;
const PROPERTY_TRAIL_CANONICAL_COMBINING_CLASS = 0;
const PROPERTY_GRAPHEME_CLUSTER_BREAK = 0;
const PROPERTY_SENTENCE_BREAK = 0;
const PROPERTY_WORD_BREAK = 0;
const PROPERTY_BIDI_PAIRED_BRACKET_TYPE = 0;
const PROPERTY_INT_LIMIT = 0;
const PROPERTY_GENERAL_CATEGORY_MASK = 0;
const PROPERTY_MASK_START = 0;
const PROPERTY_MASK_LIMIT = 0;
const PROPERTY_NUMERIC_VALUE = 0;
const PROPERTY_DOUBLE_START = 0;
const PROPERTY_DOUBLE_LIMIT = 0;
const PROPERTY_AGE = 0;
const PROPERTY_STRING_START = 0;
const PROPERTY_BIDI_MIRRORING_GLYPH = 0;
const PROPERTY_CASE_FOLDING = 0;
const PROPERTY_ISO_COMMENT = 0;
const PROPERTY_LOWERCASE_MAPPING = 0;
const PROPERTY_NAME = 0;
const PROPERTY_SIMPLE_CASE_FOLDING = 0;
const PROPERTY_SIMPLE_LOWERCASE_MAPPING = 0;
const PROPERTY_SIMPLE_TITLECASE_MAPPING = 0;
const PROPERTY_SIMPLE_UPPERCASE_MAPPING = 0;
const PROPERTY_TITLECASE_MAPPING = 0;
const PROPERTY_UNICODE_1_NAME = 0;
const PROPERTY_UPPERCASE_MAPPING = 0;
const PROPERTY_BIDI_PAIRED_BRACKET = 0;
const PROPERTY_STRING_LIMIT = 0;
const PROPERTY_SCRIPT_EXTENSIONS = 0;
const PROPERTY_OTHER_PROPERTY_START = 0;
const PROPERTY_OTHER_PROPERTY_LIMIT = 0;
const PROPERTY_INVALID_CODE = 0;
const CHAR_CATEGORY_UNASSIGNED = 0;
const CHAR_CATEGORY_GENERAL_OTHER_TYPES = 0;
const CHAR_CATEGORY_UPPERCASE_LETTER = 0;
const CHAR_CATEGORY_LOWERCASE_LETTER = 0;
const CHAR_CATEGORY_TITLECASE_LETTER = 0;
const CHAR_CATEGORY_MODIFIER_LETTER = 0;
const CHAR_CATEGORY_OTHER_LETTER = 0;
const CHAR_CATEGORY_NON_SPACING_MARK = 0;
const CHAR_CATEGORY_ENCLOSING_MARK = 0;
const CHAR_CATEGORY_COMBINING_SPACING_MARK = 0;
const CHAR_CATEGORY_DECIMAL_DIGIT_NUMBER = 0;
const CHAR_CATEGORY_LETTER_NUMBER = 0;
const CHAR_CATEGORY_OTHER_NUMBER = 0;
const CHAR_CATEGORY_SPACE_SEPARATOR = 0;
const CHAR_CATEGORY_LINE_SEPARATOR = 0;
const CHAR_CATEGORY_PARAGRAPH_SEPARATOR = 0;
const CHAR_CATEGORY_CONTROL_CHAR = 0;
const CHAR_CATEGORY_FORMAT_CHAR = 0;
const CHAR_CATEGORY_PRIVATE_USE_CHAR = 0;
const CHAR_CATEGORY_SURROGATE = 0;
const CHAR_CATEGORY_DASH_PUNCTUATION = 0;
const CHAR_CATEGORY_START_PUNCTUATION = 0;
const CHAR_CATEGORY_END_PUNCTUATION = 0;
const CHAR_CATEGORY_CONNECTOR_PUNCTUATION = 0;
const CHAR_CATEGORY_OTHER_PUNCTUATION = 0;
const CHAR_CATEGORY_MATH_SYMBOL = 0;
const CHAR_CATEGORY_CURRENCY_SYMBOL = 0;
const CHAR_CATEGORY_MODIFIER_SYMBOL = 0;
const CHAR_CATEGORY_OTHER_SYMBOL = 0;
const CHAR_CATEGORY_INITIAL_PUNCTUATION = 0;
const CHAR_CATEGORY_FINAL_PUNCTUATION = 0;
const CHAR_CATEGORY_CHAR_CATEGORY_COUNT = 0;
const CHAR_DIRECTION_LEFT_TO_RIGHT = 0;
const CHAR_DIRECTION_RIGHT_TO_LEFT = 0;
const CHAR_DIRECTION_EUROPEAN_NUMBER = 0;
const CHAR_DIRECTION_EUROPEAN_NUMBER_SEPARATOR = 0;
const CHAR_DIRECTION_EUROPEAN_NUMBER_TERMINATOR = 0;
const CHAR_DIRECTION_ARABIC_NUMBER = 0;
const CHAR_DIRECTION_COMMON_NUMBER_SEPARATOR = 0;
const CHAR_DIRECTION_BLOCK_SEPARATOR = 0;
const CHAR_DIRECTION_SEGMENT_SEPARATOR = 0;
const CHAR_DIRECTION_WHITE_SPACE_NEUTRAL = 0;
const CHAR_DIRECTION_OTHER_NEUTRAL = 0;
const CHAR_DIRECTION_LEFT_TO_RIGHT_EMBEDDING = 0;
const CHAR_DIRECTION_LEFT_TO_RIGHT_OVERRIDE = 0;
const CHAR_DIRECTION_RIGHT_TO_LEFT_ARABIC = 0;
const CHAR_DIRECTION_RIGHT_TO_LEFT_EMBEDDING = 0;
const CHAR_DIRECTION_RIGHT_TO_LEFT_OVERRIDE = 0;
const CHAR_DIRECTION_POP_DIRECTIONAL_FORMAT = 0;
const CHAR_DIRECTION_DIR_NON_SPACING_MARK = 0;
const CHAR_DIRECTION_BOUNDARY_NEUTRAL = 0;
const CHAR_DIRECTION_FIRST_STRONG_ISOLATE = 0;
const CHAR_DIRECTION_LEFT_TO_RIGHT_ISOLATE = 0;
const CHAR_DIRECTION_RIGHT_TO_LEFT_ISOLATE = 0;
const CHAR_DIRECTION_POP_DIRECTIONAL_ISOLATE = 0;
const CHAR_DIRECTION_CHAR_DIRECTION_COUNT = 0;
const BLOCK_CODE_NO_BLOCK = 0;
const BLOCK_CODE_BASIC_LATIN = 0;
const BLOCK_CODE_LATIN_1_SUPPLEMENT = 0;
const BLOCK_CODE_LATIN_EXTENDED_A = 0;
const BLOCK_CODE_LATIN_EXTENDED_B = 0;
const BLOCK_CODE_IPA_EXTENSIONS = 0;
const BLOCK_CODE_SPACING_MODIFIER_LETTERS = 0;
const BLOCK_CODE_COMBINING_DIACRITICAL_MARKS = 0;
const BLOCK_CODE_GREEK = 0;
const BLOCK_CODE_CYRILLIC = 0;
const BLOCK_CODE_ARMENIAN = 0;
const BLOCK_CODE_HEBREW = 0;
const BLOCK_CODE_ARABIC = 0;
const BLOCK_CODE_SYRIAC = 0;
const BLOCK_CODE_THAANA = 0;
const BLOCK_CODE_DEVANAGARI = 0;
const BLOCK_CODE_BENGALI = 0;
const BLOCK_CODE_GURMUKHI = 0;
const BLOCK_CODE_GUJARATI = 0;
const BLOCK_CODE_ORIYA = 0;
const BLOCK_CODE_TAMIL = 0;
const BLOCK_CODE_TELUGU = 0;
const BLOCK_CODE_KANNADA = 0;
const BLOCK_CODE_MALAYALAM = 0;
const BLOCK_CODE_SINHALA = 0;
const BLOCK_CODE_THAI = 0;
const BLOCK_CODE_LAO = 0;
const BLOCK_CODE_TIBETAN = 0;
const BLOCK_CODE_MYANMAR = 0;
const BLOCK_CODE_GEORGIAN = 0;
const BLOCK_CODE_HANGUL_JAMO = 0;
const BLOCK_CODE_ETHIOPIC = 0;
const BLOCK_CODE_CHEROKEE = 0;
const BLOCK_CODE_UNIFIED_CANADIAN_ABORIGINAL_SYLLABICS = 0;
const BLOCK_CODE_OGHAM = 0;
const BLOCK_CODE_RUNIC = 0;
const BLOCK_CODE_KHMER = 0;
const BLOCK_CODE_MONGOLIAN = 0;
const BLOCK_CODE_LATIN_EXTENDED_ADDITIONAL = 0;
const BLOCK_CODE_GREEK_EXTENDED = 0;
const BLOCK_CODE_GENERAL_PUNCTUATION = 0;
const BLOCK_CODE_SUPERSCRIPTS_AND_SUBSCRIPTS = 0;
const BLOCK_CODE_CURRENCY_SYMBOLS = 0;
const BLOCK_CODE_COMBINING_MARKS_FOR_SYMBOLS = 0;
const BLOCK_CODE_LETTERLIKE_SYMBOLS = 0;
const BLOCK_CODE_NUMBER_FORMS = 0;
const BLOCK_CODE_ARROWS = 0;
const BLOCK_CODE_MATHEMATICAL_OPERATORS = 0;
const BLOCK_CODE_MISCELLANEOUS_TECHNICAL = 0;
const BLOCK_CODE_CONTROL_PICTURES = 0;
const BLOCK_CODE_OPTICAL_CHARACTER_RECOGNITION = 0;
const BLOCK_CODE_ENCLOSED_ALPHANUMERICS = 0;
const BLOCK_CODE_BOX_DRAWING = 0;
const BLOCK_CODE_BLOCK_ELEMENTS = 0;
const BLOCK_CODE_GEOMETRIC_SHAPES = 0;
const BLOCK_CODE_MISCELLANEOUS_SYMBOLS = 0;
const BLOCK_CODE_DINGBATS = 0;
const BLOCK_CODE_BRAILLE_PATTERNS = 0;
const BLOCK_CODE_CJK_RADICALS_SUPPLEMENT = 0;
const BLOCK_CODE_KANGXI_RADICALS = 0;
const BLOCK_CODE_IDEOGRAPHIC_DESCRIPTION_CHARACTERS = 0;
const BLOCK_CODE_CJK_SYMBOLS_AND_PUNCTUATION = 0;
const BLOCK_CODE_HIRAGANA = 0;
const BLOCK_CODE_KATAKANA = 0;
const BLOCK_CODE_BOPOMOFO = 0;
const BLOCK_CODE_HANGUL_COMPATIBILITY_JAMO = 0;
const BLOCK_CODE_KANBUN = 0;
const BLOCK_CODE_BOPOMOFO_EXTENDED = 0;
const BLOCK_CODE_ENCLOSED_CJK_LETTERS_AND_MONTHS = 0;
const BLOCK_CODE_CJK_COMPATIBILITY = 0;
const BLOCK_CODE_CJK_UNIFIED_IDEOGRAPHS_EXTENSION_A = 0;
const BLOCK_CODE_CJK_UNIFIED_IDEOGRAPHS = 0;
const BLOCK_CODE_YI_SYLLABLES = 0;
const BLOCK_CODE_YI_RADICALS = 0;
const BLOCK_CODE_HANGUL_SYLLABLES = 0;
const BLOCK_CODE_HIGH_SURROGATES = 0;
const BLOCK_CODE_HIGH_PRIVATE_USE_SURROGATES = 0;
const BLOCK_CODE_LOW_SURROGATES = 0;
const BLOCK_CODE_PRIVATE_USE_AREA = 0;
const BLOCK_CODE_PRIVATE_USE = 0;
const BLOCK_CODE_CJK_COMPATIBILITY_IDEOGRAPHS = 0;
const BLOCK_CODE_ALPHABETIC_PRESENTATION_FORMS = 0;
const BLOCK_CODE_ARABIC_PRESENTATION_FORMS_A = 0;
const BLOCK_CODE_COMBINING_HALF_MARKS = 0;
const BLOCK_CODE_CJK_COMPATIBILITY_FORMS = 0;
const BLOCK_CODE_SMALL_FORM_VARIANTS = 0;
const BLOCK_CODE_ARABIC_PRESENTATION_FORMS_B = 0;
const BLOCK_CODE_SPECIALS = 0;
const BLOCK_CODE_HALFWIDTH_AND_FULLWIDTH_FORMS = 0;
const BLOCK_CODE_OLD_ITALIC = 0;
const BLOCK_CODE_GOTHIC = 0;
const BLOCK_CODE_DESERET = 0;
const BLOCK_CODE_BYZANTINE_MUSICAL_SYMBOLS = 0;
const BLOCK_CODE_MUSICAL_SYMBOLS = 0;
const BLOCK_CODE_MATHEMATICAL_ALPHANUMERIC_SYMBOLS = 0;
const BLOCK_CODE_CJK_UNIFIED_IDEOGRAPHS_EXTENSION_B = 0;
const BLOCK_CODE_CJK_COMPATIBILITY_IDEOGRAPHS_SUPPLEMENT = 0;
const BLOCK_CODE_TAGS = 0;
const BLOCK_CODE_CYRILLIC_SUPPLEMENT = 0;
const BLOCK_CODE_CYRILLIC_SUPPLEMENTARY = 0;
const BLOCK_CODE_TAGALOG = 0;
const BLOCK_CODE_HANUNOO = 0;
const BLOCK_CODE_BUHID = 0;
const BLOCK_CODE_TAGBANWA = 0;
const BLOCK_CODE_MISCELLANEOUS_MATHEMATICAL_SYMBOLS_A = 0;
const BLOCK_CODE_SUPPLEMENTAL_ARROWS_A = 0;
const BLOCK_CODE_SUPPLEMENTAL_ARROWS_B = 0;
const BLOCK_CODE_MISCELLANEOUS_MATHEMATICAL_SYMBOLS_B = 0;
const BLOCK_CODE_SUPPLEMENTAL_MATHEMATICAL_OPERATORS = 0;
const BLOCK_CODE_KATAKANA_PHONETIC_EXTENSIONS = 0;
const BLOCK_CODE_VARIATION_SELECTORS = 0;
const BLOCK_CODE_SUPPLEMENTARY_PRIVATE_USE_AREA_A = 0;
const BLOCK_CODE_SUPPLEMENTARY_PRIVATE_USE_AREA_B = 0;
const BLOCK_CODE_LIMBU = 0;
const BLOCK_CODE_TAI_LE = 0;
const BLOCK_CODE_KHMER_SYMBOLS = 0;
const BLOCK_CODE_PHONETIC_EXTENSIONS = 0;
const BLOCK_CODE_MISCELLANEOUS_SYMBOLS_AND_ARROWS = 0;
const BLOCK_CODE_YIJING_HEXAGRAM_SYMBOLS = 0;
const BLOCK_CODE_LINEAR_B_SYLLABARY = 0;
const BLOCK_CODE_LINEAR_B_IDEOGRAMS = 0;
const BLOCK_CODE_AEGEAN_NUMBERS = 0;
const BLOCK_CODE_UGARITIC = 0;
const BLOCK_CODE_SHAVIAN = 0;
const BLOCK_CODE_OSMANYA = 0;
const BLOCK_CODE_CYPRIOT_SYLLABARY = 0;
const BLOCK_CODE_TAI_XUAN_JING_SYMBOLS = 0;
const BLOCK_CODE_VARIATION_SELECTORS_SUPPLEMENT = 0;
const BLOCK_CODE_ANCIENT_GREEK_MUSICAL_NOTATION = 0;
const BLOCK_CODE_ANCIENT_GREEK_NUMBERS = 0;
const BLOCK_CODE_ARABIC_SUPPLEMENT = 0;
const BLOCK_CODE_BUGINESE = 0;
const BLOCK_CODE_CJK_STROKES = 0;
const BLOCK_CODE_COMBINING_DIACRITICAL_MARKS_SUPPLEMENT = 0;
const BLOCK_CODE_COPTIC = 0;
const BLOCK_CODE_ETHIOPIC_EXTENDED = 0;
const BLOCK_CODE_ETHIOPIC_SUPPLEMENT = 0;
const BLOCK_CODE_GEORGIAN_SUPPLEMENT = 0;
const BLOCK_CODE_GLAGOLITIC = 0;
const BLOCK_CODE_KHAROSHTHI = 0;
const BLOCK_CODE_MODIFIER_TONE_LETTERS = 0;
const BLOCK_CODE_NEW_TAI_LUE = 0;
const BLOCK_CODE_OLD_PERSIAN = 0;
const BLOCK_CODE_PHONETIC_EXTENSIONS_SUPPLEMENT = 0;
const BLOCK_CODE_SUPPLEMENTAL_PUNCTUATION = 0;
const BLOCK_CODE_SYLOTI_NAGRI = 0;
const BLOCK_CODE_TIFINAGH = 0;
const BLOCK_CODE_VERTICAL_FORMS = 0;
const BLOCK_CODE_NKO = 0;
const BLOCK_CODE_BALINESE = 0;
const BLOCK_CODE_LATIN_EXTENDED_C = 0;
const BLOCK_CODE_LATIN_EXTENDED_D = 0;
const BLOCK_CODE_PHAGS_PA = 0;
const BLOCK_CODE_PHOENICIAN = 0;
const BLOCK_CODE_CUNEIFORM = 0;
const BLOCK_CODE_CUNEIFORM_NUMBERS_AND_PUNCTUATION = 0;
const BLOCK_CODE_COUNTING_ROD_NUMERALS = 0;
const BLOCK_CODE_SUNDANESE = 0;
const BLOCK_CODE_LEPCHA = 0;
const BLOCK_CODE_OL_CHIKI = 0;
const BLOCK_CODE_CYRILLIC_EXTENDED_A = 0;
const BLOCK_CODE_VAI = 0;
const BLOCK_CODE_CYRILLIC_EXTENDED_B = 0;
const BLOCK_CODE_SAURASHTRA = 0;
const BLOCK_CODE_KAYAH_LI = 0;
const BLOCK_CODE_REJANG = 0;
const BLOCK_CODE_CHAM = 0;
const BLOCK_CODE_ANCIENT_SYMBOLS = 0;
const BLOCK_CODE_PHAISTOS_DISC = 0;
const BLOCK_CODE_LYCIAN = 0;
const BLOCK_CODE_CARIAN = 0;
const BLOCK_CODE_LYDIAN = 0;
const BLOCK_CODE_MAHJONG_TILES = 0;
const BLOCK_CODE_DOMINO_TILES = 0;
const BLOCK_CODE_SAMARITAN = 0;
const BLOCK_CODE_UNIFIED_CANADIAN_ABORIGINAL_SYLLABICS_EXTENDED = 0;
const BLOCK_CODE_TAI_THAM = 0;
const BLOCK_CODE_VEDIC_EXTENSIONS = 0;
const BLOCK_CODE_LISU = 0;
const BLOCK_CODE_BAMUM = 0;
const BLOCK_CODE_COMMON_INDIC_NUMBER_FORMS = 0;
const BLOCK_CODE_DEVANAGARI_EXTENDED = 0;
const BLOCK_CODE_HANGUL_JAMO_EXTENDED_A = 0;
const BLOCK_CODE_JAVANESE = 0;
const BLOCK_CODE_MYANMAR_EXTENDED_A = 0;
const BLOCK_CODE_TAI_VIET = 0;
const BLOCK_CODE_MEETEI_MAYEK = 0;
const BLOCK_CODE_HANGUL_JAMO_EXTENDED_B = 0;
const BLOCK_CODE_IMPERIAL_ARAMAIC = 0;
const BLOCK_CODE_OLD_SOUTH_ARABIAN = 0;
const BLOCK_CODE_AVESTAN = 0;
const BLOCK_CODE_INSCRIPTIONAL_PARTHIAN = 0;
const BLOCK_CODE_INSCRIPTIONAL_PAHLAVI = 0;
const BLOCK_CODE_OLD_TURKIC = 0;
const BLOCK_CODE_RUMI_NUMERAL_SYMBOLS = 0;
const BLOCK_CODE_KAITHI = 0;
const BLOCK_CODE_EGYPTIAN_HIEROGLYPHS = 0;
const BLOCK_CODE_ENCLOSED_ALPHANUMERIC_SUPPLEMENT = 0;
const BLOCK_CODE_ENCLOSED_IDEOGRAPHIC_SUPPLEMENT = 0;
const BLOCK_CODE_CJK_UNIFIED_IDEOGRAPHS_EXTENSION_C = 0;
const BLOCK_CODE_MANDAIC = 0;
const BLOCK_CODE_BATAK = 0;
const BLOCK_CODE_ETHIOPIC_EXTENDED_A = 0;
const BLOCK_CODE_BRAHMI = 0;
const BLOCK_CODE_BAMUM_SUPPLEMENT = 0;
const BLOCK_CODE_KANA_SUPPLEMENT = 0;
const BLOCK_CODE_PLAYING_CARDS = 0;
const BLOCK_CODE_MISCELLANEOUS_SYMBOLS_AND_PICTOGRAPHS = 0;
const BLOCK_CODE_EMOTICONS = 0;
const BLOCK_CODE_TRANSPORT_AND_MAP_SYMBOLS = 0;
const BLOCK_CODE_ALCHEMICAL_SYMBOLS = 0;
const BLOCK_CODE_CJK_UNIFIED_IDEOGRAPHS_EXTENSION_D = 0;
const BLOCK_CODE_ARABIC_EXTENDED_A = 0;
const BLOCK_CODE_ARABIC_MATHEMATICAL_ALPHABETIC_SYMBOLS = 0;
const BLOCK_CODE_CHAKMA = 0;
const BLOCK_CODE_MEETEI_MAYEK_EXTENSIONS = 0;
const BLOCK_CODE_MEROITIC_CURSIVE = 0;
const BLOCK_CODE_MEROITIC_HIEROGLYPHS = 0;
const BLOCK_CODE_MIAO = 0;
const BLOCK_CODE_SHARADA = 0;
const BLOCK_CODE_SORA_SOMPENG = 0;
const BLOCK_CODE_SUNDANESE_SUPPLEMENT = 0;
const BLOCK_CODE_TAKRI = 0;
const BLOCK_CODE_BASSA_VAH = 0;
const BLOCK_CODE_CAUCASIAN_ALBANIAN = 0;
const BLOCK_CODE_COPTIC_EPACT_NUMBERS = 0;
const BLOCK_CODE_COMBINING_DIACRITICAL_MARKS_EXTENDED = 0;
const BLOCK_CODE_DUPLOYAN = 0;
const BLOCK_CODE_ELBASAN = 0;
const BLOCK_CODE_GEOMETRIC_SHAPES_EXTENDED = 0;
const BLOCK_CODE_GRANTHA = 0;
const BLOCK_CODE_KHOJKI = 0;
const BLOCK_CODE_KHUDAWADI = 0;
const BLOCK_CODE_LATIN_EXTENDED_E = 0;
const BLOCK_CODE_LINEAR_A = 0;
const BLOCK_CODE_MAHAJANI = 0;
const BLOCK_CODE_MANICHAEAN = 0;
const BLOCK_CODE_MENDE_KIKAKUI = 0;
const BLOCK_CODE_MODI = 0;
const BLOCK_CODE_MRO = 0;
const BLOCK_CODE_MYANMAR_EXTENDED_B = 0;
const BLOCK_CODE_NABATAEAN = 0;
const BLOCK_CODE_OLD_NORTH_ARABIAN = 0;
const BLOCK_CODE_OLD_PERMIC = 0;
const BLOCK_CODE_ORNAMENTAL_DINGBATS = 0;
const BLOCK_CODE_PAHAWH_HMONG = 0;
const BLOCK_CODE_PALMYRENE = 0;
const BLOCK_CODE_PAU_CIN_HAU = 0;
const BLOCK_CODE_PSALTER_PAHLAVI = 0;
const BLOCK_CODE_SHORTHAND_FORMAT_CONTROLS = 0;
const BLOCK_CODE_SIDDHAM = 0;
const BLOCK_CODE_SINHALA_ARCHAIC_NUMBERS = 0;
const BLOCK_CODE_SUPPLEMENTAL_ARROWS_C = 0;
const BLOCK_CODE_TIRHUTA = 0;
const BLOCK_CODE_WARANG_CITI = 0;
const BLOCK_CODE_COUNT = 0;
const BLOCK_CODE_INVALID_CODE = 0;
const BPT_NONE = 0;
const BPT_OPEN = 0;
const BPT_CLOSE = 0;
const BPT_COUNT = 0;
const EA_NEUTRAL = 0;
const EA_AMBIGUOUS = 0;
const EA_HALFWIDTH = 0;
const EA_FULLWIDTH = 0;
const EA_NARROW = 0;
const EA_WIDE = 0;
const EA_COUNT = 0;
const UNICODE_CHAR_NAME = 0;
const UNICODE_10_CHAR_NAME = 0;
const EXTENDED_CHAR_NAME = 0;
const CHAR_NAME_ALIAS = 0;
const CHAR_NAME_CHOICE_COUNT = 0;
const SHORT_PROPERTY_NAME = 0;
const LONG_PROPERTY_NAME = 0;
const PROPERTY_NAME_CHOICE_COUNT = 0;
const DT_NONE = 0;
const DT_CANONICAL = 0;
const DT_COMPAT = 0;
const DT_CIRCLE = 0;
const DT_FINAL = 0;
const DT_FONT = 0;
const DT_FRACTION = 0;
const DT_INITIAL = 0;
const DT_ISOLATED = 0;
const DT_MEDIAL = 0;
const DT_NARROW = 0;
const DT_NOBREAK = 0;
const DT_SMALL = 0;
const DT_SQUARE = 0;
const DT_SUB = 0;
const DT_SUPER = 0;
const DT_VERTICAL = 0;
const DT_WIDE = 0;
const DT_COUNT = 0;
const JT_NON_JOINING = 0;
const JT_JOIN_CAUSING = 0;
const JT_DUAL_JOINING = 0;
const JT_LEFT_JOINING = 0;
const JT_RIGHT_JOINING = 0;
const JT_TRANSPARENT = 0;
const JT_COUNT = 0;
const JG_NO_JOINING_GROUP = 0;
const JG_AIN = 0;
const JG_ALAPH = 0;
const JG_ALEF = 0;
const JG_BEH = 0;
const JG_BETH = 0;
const JG_DAL = 0;
const JG_DALATH_RISH = 0;
const JG_E = 0;
const JG_FEH = 0;
const JG_FINAL_SEMKATH = 0;
const JG_GAF = 0;
const JG_GAMAL = 0;
const JG_HAH = 0;
const JG_TEH_MARBUTA_GOAL = 0;
const JG_HAMZA_ON_HEH_GOAL = 0;
const JG_HE = 0;
const JG_HEH = 0;
const JG_HEH_GOAL = 0;
const JG_HETH = 0;
const JG_KAF = 0;
const JG_KAPH = 0;
const JG_KNOTTED_HEH = 0;
const JG_LAM = 0;
const JG_LAMADH = 0;
const JG_MEEM = 0;
const JG_MIM = 0;
const JG_NOON = 0;
const JG_NUN = 0;
const JG_PE = 0;
const JG_QAF = 0;
const JG_QAPH = 0;
const JG_REH = 0;
const JG_REVERSED_PE = 0;
const JG_SAD = 0;
const JG_SADHE = 0;
const JG_SEEN = 0;
const JG_SEMKATH = 0;
const JG_SHIN = 0;
const JG_SWASH_KAF = 0;
const JG_SYRIAC_WAW = 0;
const JG_TAH = 0;
const JG_TAW = 0;
const JG_TEH_MARBUTA = 0;
const JG_TETH = 0;
const JG_WAW = 0;
const JG_YEH = 0;
const JG_YEH_BARREE = 0;
const JG_YEH_WITH_TAIL = 0;
const JG_YUDH = 0;
const JG_YUDH_HE = 0;
const JG_ZAIN = 0;
const JG_FE = 0;
const JG_KHAPH = 0;
const JG_ZHAIN = 0;
const JG_BURUSHASKI_YEH_BARREE = 0;
const JG_FARSI_YEH = 0;
const JG_NYA = 0;
const JG_ROHINGYA_YEH = 0;
const JG_MANICHAEAN_ALEPH = 0;
const JG_MANICHAEAN_AYIN = 0;
const JG_MANICHAEAN_BETH = 0;
const JG_MANICHAEAN_DALETH = 0;
const JG_MANICHAEAN_DHAMEDH = 0;
const JG_MANICHAEAN_FIVE = 0;
const JG_MANICHAEAN_GIMEL = 0;
const JG_MANICHAEAN_HETH = 0;
const JG_MANICHAEAN_HUNDRED = 0;
const JG_MANICHAEAN_KAPH = 0;
const JG_MANICHAEAN_LAMEDH = 0;
const JG_MANICHAEAN_MEM = 0;
const JG_MANICHAEAN_NUN = 0;
const JG_MANICHAEAN_ONE = 0;
const JG_MANICHAEAN_PE = 0;
const JG_MANICHAEAN_QOPH = 0;
const JG_MANICHAEAN_RESH = 0;
const JG_MANICHAEAN_SADHE = 0;
const JG_MANICHAEAN_SAMEKH = 0;
const JG_MANICHAEAN_TAW = 0;
const JG_MANICHAEAN_TEN = 0;
const JG_MANICHAEAN_TETH = 0;
const JG_MANICHAEAN_THAMEDH = 0;
const JG_MANICHAEAN_TWENTY = 0;
const JG_MANICHAEAN_WAW = 0;
const JG_MANICHAEAN_YODH = 0;
const JG_MANICHAEAN_ZAYIN = 0;
const JG_STRAIGHT_WAW = 0;
const JG_COUNT = 0;
const GCB_OTHER = 0;
const GCB_CONTROL = 0;
const GCB_CR = 0;
const GCB_EXTEND = 0;
const GCB_L = 0;
const GCB_LF = 0;
const GCB_LV = 0;
const GCB_LVT = 0;
const GCB_T = 0;
const GCB_V = 0;
const GCB_SPACING_MARK = 0;
const GCB_PREPEND = 0;
const GCB_REGIONAL_INDICATOR = 0;
const GCB_COUNT = 0;
const WB_OTHER = 0;
const WB_ALETTER = 0;
const WB_FORMAT = 0;
const WB_KATAKANA = 0;
const WB_MIDLETTER = 0;
const WB_MIDNUM = 0;
const WB_NUMERIC = 0;
const WB_EXTENDNUMLET = 0;
const WB_CR = 0;
const WB_EXTEND = 0;
const WB_LF = 0;
const WB_MIDNUMLET = 0;
const WB_NEWLINE = 0;
const WB_REGIONAL_INDICATOR = 0;
const WB_HEBREW_LETTER = 0;
const WB_SINGLE_QUOTE = 0;
const WB_DOUBLE_QUOTE = 0;
const WB_COUNT = 0;
const SB_OTHER = 0;
const SB_ATERM = 0;
const SB_CLOSE = 0;
const SB_FORMAT = 0;
const SB_LOWER = 0;
const SB_NUMERIC = 0;
const SB_OLETTER = 0;
const SB_SEP = 0;
const SB_SP = 0;
const SB_STERM = 0;
const SB_UPPER = 0;
const SB_CR = 0;
const SB_EXTEND = 0;
const SB_LF = 0;
const SB_SCONTINUE = 0;
const SB_COUNT = 0;
const LB_UNKNOWN = 0;
const LB_AMBIGUOUS = 0;
const LB_ALPHABETIC = 0;
const LB_BREAK_BOTH = 0;
const LB_BREAK_AFTER = 0;
const LB_BREAK_BEFORE = 0;
const LB_MANDATORY_BREAK = 0;
const LB_CONTINGENT_BREAK = 0;
const LB_CLOSE_PUNCTUATION = 0;
const LB_COMBINING_MARK = 0;
const LB_CARRIAGE_RETURN = 0;
const LB_EXCLAMATION = 0;
const LB_GLUE = 0;
const LB_HYPHEN = 0;
const LB_IDEOGRAPHIC = 0;
const LB_INSEPARABLE = 0;
const LB_INSEPERABLE = 0;
const LB_INFIX_NUMERIC = 0;
const LB_LINE_FEED = 0;
const LB_NONSTARTER = 0;
const LB_NUMERIC = 0;
const LB_OPEN_PUNCTUATION = 0;
const LB_POSTFIX_NUMERIC = 0;
const LB_PREFIX_NUMERIC = 0;
const LB_QUOTATION = 0;
const LB_COMPLEX_CONTEXT = 0;
const LB_SURROGATE = 0;
const LB_SPACE = 0;
const LB_BREAK_SYMBOLS = 0;
const LB_ZWSPACE = 0;
const LB_NEXT_LINE = 0;
const LB_WORD_JOINER = 0;
const LB_H2 = 0;
const LB_H3 = 0;
const LB_JL = 0;
const LB_JT = 0;
const LB_JV = 0;
const LB_CLOSE_PARENTHESIS = 0;
const LB_CONDITIONAL_JAPANESE_STARTER = 0;
const LB_HEBREW_LETTER = 0;
const LB_REGIONAL_INDICATOR = 0;
const LB_COUNT = 0;
const NT_NONE = 0;
const NT_DECIMAL = 0;
const NT_DIGIT = 0;
const NT_NUMERIC = 0;
const NT_COUNT = 0;
const HST_NOT_APPLICABLE = 0;
const HST_LEADING_JAMO = 0;
const HST_VOWEL_JAMO = 0;
const HST_TRAILING_JAMO = 0;
const HST_LV_SYLLABLE = 0;
const HST_LVT_SYLLABLE = 0;
const HST_COUNT = 0;
const FOLD_CASE_DEFAULT = 0;
const FOLD_CASE_EXCLUDE_SPECIAL_I = 0;
static function hasBinaryProperty($codepoint, $property): ?bool;
static function charAge($codepoint): ?array;
static function charDigitValue($codepoint): ?int;
static function charDirection($codepoint): ?int;
static function charFromName($name, $type): ?int;
static function charMirror($codepoint): string|int|null;
static function charName($codepoint, $type): ?string;
static function charType($codepoint): ?int;
static function chr($codepoint): ?string;
static function digit($codepoint, $base): int|false|null;
static function enumCharNames($start, $end, callable $callback, $type): bool;
static function enumCharTypes(callable $callback): void;
static function foldCase($codepoint, $options): string|int|null;
static function forDigit($digit, $base): int;
static function getBidiPairedBracket($codepoint): string|int|null;
static function getBlockCode($codepoint): ?int;
static function getCombiningClass($codepoint): ?int;
static function getFC_NFKC_Closure($codepoint): string|false|null;
static function getIntPropertyMaxValue($property): int;
static function getIntPropertyMinValue($property): int;
static function getIntPropertyValue($codepoint, $property): ?int;
static function getNumericValue($codepoint): ?float;
static function getPropertyEnum($alias): int;
static function getPropertyName($property, $type): string|false;
static function getPropertyValueEnum($property, $name): int;
static function getPropertyValueName($property, $value, $type): string|false;
static function getUnicodeVersion(): array;
static function isalnum($codepoint): ?bool;
static function isalpha($codepoint): ?bool;
static function isbase($codepoint): ?bool;
static function isblank($codepoint): ?bool;
static function iscntrl($codepoint): ?bool;
static function isdefined($codepoint): ?bool;
static function isdigit($codepoint): ?bool;
static function isgraph($codepoint): ?bool;
static function isIDIgnorable($codepoint): ?bool;
static function isIDPart($codepoint): ?bool;
static function isIDStart($codepoint): ?bool;
static function isISOControl($codepoint): ?bool;
static function isJavaIDPart($codepoint): ?bool;
static function isJavaIDStart($codepoint): ?bool;
static function isJavaSpaceChar($codepoint): ?bool;
static function islower($codepoint): ?bool;
static function isMirrored($codepoint): ?bool;
static function isprint($codepoint): ?bool;
static function ispunct($codepoint): ?bool;
static function isspace($codepoint): ?bool;
static function istitle($codepoint): ?bool;
static function isUAlphabetic($codepoint): ?bool;
static function isULowercase($codepoint): ?bool;
static function isupper($codepoint): ?bool;
static function isUUppercase($codepoint): ?bool;
static function isUWhiteSpace($codepoint): ?bool;
static function isWhitespace($codepoint): ?bool;
static function isxdigit($codepoint): ?bool;
static function ord($character): ?int;
static function tolower($codepoint): string|int|null;
static function totitle($codepoint): string|int|null;
static function toupper($codepoint): string|int|null;
}
class IntlCodePointBreakIterator extends \IntlBreakIterator {
function getLastCodePoint(): int;
}
class IntlDateFormatter {
const FULL = 0;
const LONG = 0;
const MEDIUM = 0;
const SHORT = 0;
const NONE = 0;
const RELATIVE_FULL = 0;
const RELATIVE_LONG = 0;
const RELATIVE_MEDIUM = 0;
const RELATIVE_SHORT = 0;
const PATTERN = 0;
const GREGORIAN = 0;
const TRADITIONAL = 0;
function __construct($locale, $dateType, $timeType, $timezone, $calendar, $pattern);
static function create($locale, $dateType, $timeType, $timezone, IntlCalendar|int|null $calendar, $pattern): ?IntlDateFormatter;
function getDateType(): int|false;
function getTimeType(): int|false;
function getCalendar(): int|false;
function setCalendar(IntlCalendar|int|null $calendar): bool;
function getTimeZoneId(): string|false;
function getCalendarObject(): IntlCalendar|false|null;
function getTimeZone(): IntlTimeZone|false;
function setTimeZone($timezone): bool;
function setPattern($pattern): bool;
function getPattern(): string|false;
function getLocale($type): string|false;
function setLenient($lenient): void;
function isLenient(): bool;
function format($datetime): string|false;
static function formatObject($datetime, $format, $locale): string|false;
function parse($string, &$offset): int|float|false;
function parseToCalendar($string, &$offset): int|float|false;
function localtime($string, &$offset): array|false;
function getErrorCode(): int;
function getErrorMessage(): string;
}
class IntlDatePatternGenerator {
function __construct($locale);
static function create($locale): ?IntlDatePatternGenerator;
function getBestPattern($skeleton): string|false;
}
class IntlException extends \Exception {

}
class IntlGregorianCalendar extends \IntlCalendar {
static function createFromDate($year, $month, $dayOfMonth): static;
static function createFromDateTime($year, $month, $dayOfMonth, $hour, $minute, $second): static;
function __construct($timezoneOrYear, $localeOrMonth, $day, $hour, $minute, $second);
function setGregorianChange($timestamp): bool;
function getGregorianChange(): float;
function isLeapYear($year): bool;
}
class IntlIterator implements \Iterator {
function current(): mixed;
function key(): mixed;
function next(): void;
function rewind(): void;
function valid(): bool;
}
class IntlPartsIterator extends \IntlIterator {
const KEY_SEQUENTIAL = 0;
const KEY_LEFT = 0;
const KEY_RIGHT = 0;
function getBreakIterator(): IntlBreakIterator;
function getRuleStatus(): int;
}
class IntlRuleBasedBreakIterator extends \IntlBreakIterator {
function __construct($rules, $compiled);
function getBinaryRules(): string|false;
function getRules(): string|false;
function getRuleStatus(): int;
function getRuleStatusVec(): array|false;
}
class IntlTimeZone {
const DISPLAY_SHORT = 0;
const DISPLAY_LONG = 0;
const DISPLAY_SHORT_GENERIC = 0;
const DISPLAY_LONG_GENERIC = 0;
const DISPLAY_SHORT_GMT = 0;
const DISPLAY_LONG_GMT = 0;
const DISPLAY_SHORT_COMMONLY_USED = 0;
const DISPLAY_GENERIC_LOCATION = 0;
const TYPE_ANY = 0;
const TYPE_CANONICAL = 0;
const TYPE_CANONICAL_LOCATION = 0;
static function countEquivalentIDs($timezoneId): int|false;
static function createDefault(): IntlTimeZone;
static function createEnumeration($countryOrRawOffset): IntlIterator|false;
static function createTimeZone($timezoneId): ?IntlTimeZone;
static function createTimeZoneIDEnumeration($type, $region, $rawOffset): IntlIterator|false;
static function fromDateTimeZone(DateTimeZone $timezone): ?IntlTimeZone;
static function getCanonicalID($timezoneId, &$isSystemId): string|false;
function getDisplayName($dst, $style, $locale): string|false;
function getDSTSavings(): int;
static function getEquivalentID($timezoneId, $offset): string|false;
function getErrorCode(): int|false;
function getErrorMessage(): string|false;
static function getGMT(): IntlTimeZone;
static function getIanaID($timezoneId): string|false;
function getID(): string|false;
function getOffset($timestamp, $local, &$rawOffset, &$dstOffset): bool;
function getRawOffset(): int;
static function getRegion($timezoneId): string|false;
static function getTZDataVersion(): string|false;
static function getUnknown(): IntlTimeZone;
static function getWindowsID($timezoneId): string|false;
static function getIDForWindowsID($timezoneId, $region): string|false;
function hasSameRules(IntlTimeZone $other): bool;
function toDateTimeZone(): DateTimeZone|false;
function useDaylightTime(): bool;
}
class InvalidArgumentException extends \LogicException {

}
/**
* @template TKey
* @template TValue
* @extends Traversable<TKey, TValue> */
interface Iterator extends \Traversable {
/**
* @return TValue */
function current(): mixed;
function next(): void;
/**
* @return TKey */
function key(): mixed;
function valid(): bool;
function rewind(): void;
}
/**
* @template TKey
* @template TValue
* @extends Traversable<TKey, TValue> */
interface IteratorAggregate extends \Traversable {
/**
* @return Traversable<TKey, TValue> */
function getIterator(): Traversable;
}
/**
* @template TKey
* @template TValue
* @template TIterator
* @implements Iterator<TKey, TValue> */
class IteratorIterator implements \Iterator, \OuterIterator {
function __construct(Traversable $iterator, $class);
function getInnerIterator(): ?Iterator;
function rewind(): void;
function valid(): bool;
function key(): mixed;
function current(): mixed;
function next(): void;
}
class JsonException extends \Exception {

}
interface JsonSerializable {
function jsonSerialize(): mixed;
}
class LengthException extends \LogicException {

}
class LibXMLError {
public int $level;
public int $code;
public int $column;
public string $message;
public string $file;
public int $line;
}
class LimitIterator extends \IteratorIterator {
function __construct(Iterator $iterator, $offset, $limit);
function rewind(): void;
function valid(): bool;
function next(): void;
function seek($offset): int;
function getPosition(): int;
}
class Locale {
const ACTUAL_LOCALE = 0;
const VALID_LOCALE = 0;
const DEFAULT_LOCALE = 0;
const LANG_TAG = 0;
const EXTLANG_TAG = 0;
const SCRIPT_TAG = 0;
const REGION_TAG = 0;
const VARIANT_TAG = 0;
const GRANDFATHERED_LANG_TAG = 0;
const PRIVATE_TAG = 0;
static function getDefault(): string;
static function setDefault($locale): true;
static function getPrimaryLanguage($locale): ?string;
static function getScript($locale): ?string;
static function getRegion($locale): ?string;
static function getKeywords($locale): array|false|null;
static function getDisplayScript($locale, $displayLocale): string|false;
static function getDisplayRegion($locale, $displayLocale): string|false;
static function getDisplayName($locale, $displayLocale): string|false;
static function getDisplayLanguage($locale, $displayLocale): string|false;
static function getDisplayVariant($locale, $displayLocale): string|false;
static function composeLocale(array $subtags): string|false;
static function parseLocale($locale): ?array;
static function getAllVariants($locale): ?array;
static function filterMatches($languageTag, $locale, $canonicalize): ?bool;
static function lookup(array $languageTag, $locale, $canonicalize, $defaultLocale): ?string;
static function canonicalize($locale): ?string;
static function acceptFromHttp($header): string|false;
}
class LogicException extends \Exception {

}
class MessageFormatter {
function __construct($locale, $pattern);
static function create($locale, $pattern): ?MessageFormatter;
function format(array $values): string|false;
static function formatMessage($locale, $pattern, array $values): string|false;
function parse($string): array|false;
static function parseMessage($locale, $pattern, $message): array|false;
function setPattern($pattern): bool;
function getPattern(): string|false;
function getLocale(): string;
function getErrorCode(): int;
function getErrorMessage(): string;
}
class MultipleIterator implements \Iterator {
const MIT_NEED_ANY = 0;
const MIT_NEED_ALL = 0;
const MIT_KEYS_NUMERIC = 0;
const MIT_KEYS_ASSOC = 0;
function __construct($flags);
function getFlags(): int;
function setFlags($flags): void;
function attachIterator(Iterator $iterator, $info): void;
function detachIterator(Iterator $iterator): void;
function containsIterator(Iterator $iterator): bool;
function countIterators(): int;
function rewind(): void;
function valid(): bool;
function key(): array;
function current(): array;
function next(): void;
function __debugInfo(): array;
}
class NoRewindIterator extends \IteratorIterator {
function __construct(Iterator $iterator);
function rewind(): void;
function valid(): bool;
function key(): mixed;
function current(): mixed;
function next(): void;
}
class Normalizer {
const FORM_D = 0;
const NFD = 0;
const FORM_KD = 0;
const NFKD = 0;
const FORM_C = 0;
const NFC = 0;
const FORM_KC = 0;
const NFKC = 0;
const FORM_KC_CF = 0;
const NFKC_CF = 0;
static function normalize($string, $form): string|false;
static function isNormalized($string, $form): bool;
static function getRawDecomposition($string, $form): ?string;
}
class NumberFormatter {
const PATTERN_DECIMAL = 0;
const DECIMAL = 0;
const CURRENCY = 0;
const PERCENT = 0;
const SCIENTIFIC = 0;
const SPELLOUT = 0;
const ORDINAL = 0;
const DURATION = 0;
const PATTERN_RULEBASED = 0;
const IGNORE = 0;
const CURRENCY_ACCOUNTING = 0;
const DEFAULT_STYLE = 0;
const ROUND_CEILING = 0;
const ROUND_FLOOR = 0;
const ROUND_DOWN = 0;
const ROUND_UP = 0;
const ROUND_TOWARD_ZERO = 0;
const ROUND_AWAY_FROM_ZERO = 0;
const ROUND_HALFEVEN = 0;
const ROUND_HALFODD = 0;
const ROUND_HALFDOWN = 0;
const ROUND_HALFUP = 0;
const PAD_BEFORE_PREFIX = 0;
const PAD_AFTER_PREFIX = 0;
const PAD_BEFORE_SUFFIX = 0;
const PAD_AFTER_SUFFIX = 0;
const PARSE_INT_ONLY = 0;
const GROUPING_USED = 0;
const DECIMAL_ALWAYS_SHOWN = 0;
const MAX_INTEGER_DIGITS = 0;
const MIN_INTEGER_DIGITS = 0;
const INTEGER_DIGITS = 0;
const MAX_FRACTION_DIGITS = 0;
const MIN_FRACTION_DIGITS = 0;
const FRACTION_DIGITS = 0;
const MULTIPLIER = 0;
const GROUPING_SIZE = 0;
const ROUNDING_MODE = 0;
const ROUNDING_INCREMENT = 0;
const FORMAT_WIDTH = 0;
const PADDING_POSITION = 0;
const SECONDARY_GROUPING_SIZE = 0;
const SIGNIFICANT_DIGITS_USED = 0;
const MIN_SIGNIFICANT_DIGITS = 0;
const MAX_SIGNIFICANT_DIGITS = 0;
const LENIENT_PARSE = 0;
const POSITIVE_PREFIX = 0;
const POSITIVE_SUFFIX = 0;
const NEGATIVE_PREFIX = 0;
const NEGATIVE_SUFFIX = 0;
const PADDING_CHARACTER = 0;
const CURRENCY_CODE = 0;
const DEFAULT_RULESET = 0;
const PUBLIC_RULESETS = 0;
const DECIMAL_SEPARATOR_SYMBOL = 0;
const GROUPING_SEPARATOR_SYMBOL = 0;
const PATTERN_SEPARATOR_SYMBOL = 0;
const PERCENT_SYMBOL = 0;
const ZERO_DIGIT_SYMBOL = 0;
const DIGIT_SYMBOL = 0;
const MINUS_SIGN_SYMBOL = 0;
const PLUS_SIGN_SYMBOL = 0;
const CURRENCY_SYMBOL = 0;
const INTL_CURRENCY_SYMBOL = 0;
const MONETARY_SEPARATOR_SYMBOL = 0;
const EXPONENTIAL_SYMBOL = 0;
const PERMILL_SYMBOL = 0;
const PAD_ESCAPE_SYMBOL = 0;
const INFINITY_SYMBOL = 0;
const NAN_SYMBOL = 0;
const SIGNIFICANT_DIGIT_SYMBOL = 0;
const MONETARY_GROUPING_SEPARATOR_SYMBOL = 0;
const TYPE_DEFAULT = 0;
const TYPE_INT32 = 0;
const TYPE_INT64 = 0;
const TYPE_DOUBLE = 0;
const TYPE_CURRENCY = 0;
function __construct($locale, $style, $pattern);
static function create($locale, $style, $pattern): ?NumberFormatter;
function format($num, $type): string|false;
function parse($string, $type, &$offset): int|float|false;
function formatCurrency($amount, $currency): string|false;
function parseCurrency($string, &$currency, &$offset): float|false;
function setAttribute($attribute, $value): bool;
function getAttribute($attribute): int|float|false;
function setTextAttribute($attribute, $value): bool;
function getTextAttribute($attribute): string|false;
function setSymbol($symbol, $value): bool;
function getSymbol($symbol): string|false;
function setPattern($pattern): bool;
function getPattern(): string|false;
function getLocale($type): string|false;
function getErrorCode(): int;
function getErrorMessage(): string;
}
class OpenSSLAsymmetricKey {

}
class OpenSSLCertificate {

}
class OpenSSLCertificateSigningRequest {

}
class OutOfBoundsException extends \RuntimeException {

}
class OutOfRangeException extends \LogicException {

}
interface OuterIterator extends \Iterator {
function getInnerIterator(): ?Iterator;
}
class OverflowException extends \RuntimeException {

}
class Override {
function __construct();
}
class PDO {
const PARAM_NULL = 0;
const PARAM_BOOL = 0;
const PARAM_INT = 0;
const PARAM_STR = 0;
const PARAM_LOB = 0;
const PARAM_STMT = 0;
const PARAM_INPUT_OUTPUT = 0;
const PARAM_STR_NATL = 0;
const PARAM_STR_CHAR = 0;
const PARAM_EVT_ALLOC = 0;
const PARAM_EVT_FREE = 0;
const PARAM_EVT_EXEC_PRE = 0;
const PARAM_EVT_EXEC_POST = 0;
const PARAM_EVT_FETCH_PRE = 0;
const PARAM_EVT_FETCH_POST = 0;
const PARAM_EVT_NORMALIZE = 0;
const FETCH_DEFAULT = 0;
const FETCH_LAZY = 0;
const FETCH_ASSOC = 0;
const FETCH_NUM = 0;
const FETCH_BOTH = 0;
const FETCH_OBJ = 0;
const FETCH_BOUND = 0;
const FETCH_COLUMN = 0;
const FETCH_CLASS = 0;
const FETCH_INTO = 0;
const FETCH_FUNC = 0;
const FETCH_GROUP = 0;
const FETCH_UNIQUE = 0;
const FETCH_KEY_PAIR = 0;
const FETCH_CLASSTYPE = 0;
const FETCH_SERIALIZE = 0;
const FETCH_PROPS_LATE = 0;
const FETCH_NAMED = 0;
const ATTR_AUTOCOMMIT = 0;
const ATTR_PREFETCH = 0;
const ATTR_TIMEOUT = 0;
const ATTR_ERRMODE = 0;
const ATTR_SERVER_VERSION = 0;
const ATTR_CLIENT_VERSION = 0;
const ATTR_SERVER_INFO = 0;
const ATTR_CONNECTION_STATUS = 0;
const ATTR_CASE = 0;
const ATTR_CURSOR_NAME = 0;
const ATTR_CURSOR = 0;
const ATTR_ORACLE_NULLS = 0;
const ATTR_PERSISTENT = 0;
const ATTR_STATEMENT_CLASS = 0;
const ATTR_FETCH_TABLE_NAMES = 0;
const ATTR_FETCH_CATALOG_NAMES = 0;
const ATTR_DRIVER_NAME = 0;
const ATTR_STRINGIFY_FETCHES = 0;
const ATTR_MAX_COLUMN_LEN = 0;
const ATTR_EMULATE_PREPARES = 0;
const ATTR_DEFAULT_FETCH_MODE = 0;
const ATTR_DEFAULT_STR_PARAM = 0;
const ERRMODE_SILENT = 0;
const ERRMODE_WARNING = 0;
const ERRMODE_EXCEPTION = 0;
const CASE_NATURAL = 0;
const CASE_LOWER = 0;
const CASE_UPPER = 0;
const NULL_NATURAL = 0;
const NULL_EMPTY_STRING = 0;
const NULL_TO_STRING = 0;
const ERR_NONE = 0;
const FETCH_ORI_NEXT = 0;
const FETCH_ORI_PRIOR = 0;
const FETCH_ORI_FIRST = 0;
const FETCH_ORI_LAST = 0;
const FETCH_ORI_ABS = 0;
const FETCH_ORI_REL = 0;
const CURSOR_FWDONLY = 0;
const CURSOR_SCROLL = 0;
const SQLITE_DETERMINISTIC = 0;
const SQLITE_ATTR_OPEN_FLAGS = 0;
const SQLITE_OPEN_READONLY = 0;
const SQLITE_OPEN_READWRITE = 0;
const SQLITE_OPEN_CREATE = 0;
const SQLITE_ATTR_READONLY_STATEMENT = 0;
const SQLITE_ATTR_EXTENDED_RESULT_CODES = 0;
function __construct($dsn, $username, $password, ?array $options);
static function connect($dsn, $username, $password, ?array $options): static;
function beginTransaction(): bool;
function commit(): bool;
function errorCode(): ?string;
function errorInfo(): array;
function exec($statement): int|false;
function getAttribute($attribute): mixed;
static function getAvailableDrivers(): array;
function inTransaction(): bool;
function lastInsertId($name): string|false;
function prepare($query, array $options): PDOStatement|false;
function query($query, $fetchMode, ...$fetchModeArgs): PDOStatement|false;
function quote($string, $type): string|false;
function rollBack(): bool;
function setAttribute($attribute, $value): bool;
}
class PDOException extends \RuntimeException {
public $code;
public ?array $errorInfo;
}
class PDORow {
public string $queryString;
}
class PDOStatement implements \IteratorAggregate {
public string $queryString;
function bindColumn($column, mixed &$var, $type, $maxLength, $driverOptions): bool;
function bindParam($param, mixed &$var, $type, $maxLength, $driverOptions): bool;
function bindValue($param, $value, $type): bool;
function closeCursor(): bool;
function columnCount(): int;
function debugDumpParams(): ?bool;
function errorCode(): ?string;
function errorInfo(): array;
function execute(?array $params): bool;
function fetch($mode, $cursorOrientation, $cursorOffset): mixed;
function fetchAll($mode, ...$args): array;
function fetchColumn($column): mixed;
function fetchObject($class, array $constructorArgs): object|false;
function getAttribute($name): mixed;
function getColumnMeta($column): array|false;
function nextRowset(): bool;
function rowCount(): int;
function setAttribute($attribute, $value): bool;
function setFetchMode($mode, ...$args): true;
function getIterator(): Iterator;
}
class ParentIterator extends \RecursiveFilterIterator {
function __construct(RecursiveIterator $iterator);
function accept(): bool;
}
class ParseError extends \CompileError {

}
class Phar extends \RecursiveDirectoryIterator implements \ArrayAccess, \Countable {
const BZ2 = 0;
const GZ = 0;
const NONE = 0;
const PHAR = 0;
const TAR = 0;
const ZIP = 0;
const COMPRESSED = 0;
const PHP = 0;
const PHPS = 0;
const MD5 = 0;
const OPENSSL = 0;
const OPENSSL_SHA256 = 0;
const OPENSSL_SHA512 = 0;
const SHA1 = 0;
const SHA256 = 0;
const SHA512 = 0;
function __construct($filename, $flags, $alias);
function __destruct();
function addEmptyDir($directory): void;
function addFile($filename, $localName): void;
function addFromString($localName, $contents): void;
function buildFromDirectory($directory, $pattern): array;
function buildFromIterator(Traversable $iterator, $baseDirectory): array;
function compressFiles($compression): void;
function decompressFiles(): true;
function compress($compression, $extension): ?Phar;
function decompress($extension): ?Phar;
function convertToExecutable($format, $compression, $extension): ?Phar;
function convertToData($format, $compression, $extension): ?PharData;
function copy($from, $to): true;
function count($mode): int;
function delete($localName): true;
function delMetadata(): true;
function extractTo($directory, array|string|null $files, $overwrite): bool;
function getAlias(): ?string;
function getPath(): string;
function getMetadata(array $unserializeOptions): mixed;
function getModified(): bool;
function getSignature(): array|false;
function getStub(): string;
function getVersion(): string;
function hasMetadata(): bool;
function isBuffering(): bool;
function isCompressed(): int|false;
function isFileFormat($format): bool;
function isWritable(): bool;
function offsetExists($localName): bool;
function offsetGet($localName): SplFileInfo;
function offsetSet($localName, $value): void;
function offsetUnset($localName): void;
function setAlias($alias): true;
function setDefaultStub($index, $webIndex): true;
function setMetadata($metadata): void;
function setSignatureAlgorithm($algo, $privateKey): void;
function setStub($stub, $length): true;
function startBuffering(): void;
function stopBuffering(): void;
static function apiVersion(): string;
static function canCompress($compression): bool;
static function canWrite(): bool;
static function createDefaultStub($index, $webIndex): string;
static function getSupportedCompression(): array;
static function getSupportedSignatures(): array;
static function interceptFileFuncs(): void;
static function isValidPharFilename($filename, $executable): bool;
static function loadPhar($filename, $alias): bool;
static function mapPhar($alias, $offset): bool;
static function running($returnPhar): string;
static function mount($pharPath, $externalPath): void;
static function mungServer(array $variables): void;
static function unlinkArchive($filename): true;
static function webPhar($alias, $index, $fileNotFoundScript, array $mimeTypes, ?callable $rewrite): void;
}
class PharData extends \RecursiveDirectoryIterator implements \ArrayAccess, \Countable {
function __construct($filename, $flags, $alias, $format);
function __destruct();
function addEmptyDir($directory): void;
function addFile($filename, $localName): void;
function addFromString($localName, $contents): void;
function buildFromDirectory($directory, $pattern): array;
function buildFromIterator(Traversable $iterator, $baseDirectory): array;
function compressFiles($compression): void;
function decompressFiles(): true;
function compress($compression, $extension): ?PharData;
function decompress($extension): ?PharData;
function convertToExecutable($format, $compression, $extension): ?Phar;
function convertToData($format, $compression, $extension): ?PharData;
function copy($from, $to): true;
function count($mode): int;
function delete($localName): true;
function delMetadata(): true;
function extractTo($directory, array|string|null $files, $overwrite): bool;
function getAlias(): ?string;
function getPath(): string;
function getMetadata(array $unserializeOptions): mixed;
function getModified(): bool;
function getSignature(): array|false;
function getStub(): string;
function getVersion(): string;
function hasMetadata(): bool;
function isBuffering(): bool;
function isCompressed(): int|false;
function isFileFormat($format): bool;
function isWritable(): bool;
function offsetExists($localName): bool;
function offsetGet($localName): SplFileInfo;
function offsetSet($localName, $value): void;
function offsetUnset($localName): void;
function setAlias($alias): bool;
function setDefaultStub($index, $webIndex): bool;
function setMetadata($metadata): void;
function setSignatureAlgorithm($algo, $privateKey): void;
function setStub($stub, $length): true;
function startBuffering(): void;
function stopBuffering(): void;
static function apiVersion(): string;
static function canCompress($compression): bool;
static function canWrite(): bool;
static function createDefaultStub($index, $webIndex): string;
static function getSupportedCompression(): array;
static function getSupportedSignatures(): array;
static function interceptFileFuncs(): void;
static function isValidPharFilename($filename, $executable): bool;
static function loadPhar($filename, $alias): bool;
static function mapPhar($alias, $offset): bool;
static function running($returnPhar): string;
static function mount($pharPath, $externalPath): void;
static function mungServer(array $variables): void;
static function unlinkArchive($filename): true;
static function webPhar($alias, $index, $fileNotFoundScript, array $mimeTypes, ?callable $rewrite): void;
}
class PharException extends \Exception {

}
class PharFileInfo extends \SplFileInfo {
function __construct($filename);
function __destruct();
function chmod($perms): void;
function compress($compression): true;
function decompress(): true;
function delMetadata(): true;
function getCompressedSize(): int;
function getCRC32(): int;
function getContent(): string;
function getMetadata(array $unserializeOptions): mixed;
function getPharFlags(): int;
function hasMetadata(): bool;
function isCompressed($compression): bool;
function isCRCChecked(): bool;
function setMetadata($metadata): void;
}
class PhpToken implements \Stringable {
public int $id;
public string $text;
public int $line;
public int $pos;
static function tokenize($code, $flags): array;
function __construct($id, $text, $line, $pos);
function is($kind): bool;
function isIgnorable(): bool;
function getTokenName(): ?string;
function __toString(): string;
}
enum PropertyHookType {
case Get;
case Set;
public string $name;
public string $value;
static function cases(): array;
static function from($value): static;
static function tryFrom($value): ?static;
}
class RangeException extends \RuntimeException {

}
class RecursiveArrayIterator extends \ArrayIterator implements \RecursiveIterator {
const CHILD_ARRAYS_ONLY = 0;
function hasChildren(): bool;
function getChildren(): ?RecursiveArrayIterator;
}
class RecursiveCachingIterator extends \CachingIterator implements \RecursiveIterator {
function __construct(Iterator $iterator, $flags);
function hasChildren(): bool;
function getChildren(): ?RecursiveCachingIterator;
}
class RecursiveCallbackFilterIterator extends \CallbackFilterIterator implements \RecursiveIterator {
function __construct(RecursiveIterator $iterator, callable $callback);
function hasChildren(): bool;
function getChildren(): RecursiveCallbackFilterIterator;
}
class RecursiveDirectoryIterator extends \FilesystemIterator implements \RecursiveIterator {
function __construct($directory, $flags);
function hasChildren($allowLinks): bool;
function getChildren(): RecursiveDirectoryIterator;
function getSubPath(): string;
function getSubPathname(): string;
}
class RecursiveFilterIterator extends \FilterIterator implements \RecursiveIterator {
function __construct(RecursiveIterator $iterator);
function hasChildren(): bool;
function getChildren(): ?RecursiveFilterIterator;
}
interface RecursiveIterator extends \Iterator {
function hasChildren(): bool;
function getChildren(): ?RecursiveIterator;
}
class RecursiveIteratorIterator implements \OuterIterator {
const LEAVES_ONLY = 0;
const SELF_FIRST = 0;
const CHILD_FIRST = 0;
const CATCH_GET_CHILD = 0;
function __construct(Traversable $iterator, $mode, $flags);
function rewind(): void;
function valid(): bool;
function key(): mixed;
function current(): mixed;
function next(): void;
function getDepth(): int;
function getSubIterator($level): ?RecursiveIterator;
function getInnerIterator(): RecursiveIterator;
function beginIteration(): void;
function endIteration(): void;
function callHasChildren(): bool;
function callGetChildren(): ?RecursiveIterator;
function beginChildren(): void;
function endChildren(): void;
function nextElement(): void;
function setMaxDepth($maxDepth): void;
function getMaxDepth(): int|false;
}
class RecursiveRegexIterator extends \RegexIterator implements \RecursiveIterator {
function __construct(RecursiveIterator $iterator, $pattern, $mode, $flags, $pregFlags);
function accept(): bool;
function hasChildren(): bool;
function getChildren(): RecursiveRegexIterator;
}
class RecursiveTreeIterator extends \RecursiveIteratorIterator {
const BYPASS_CURRENT = 0;
const BYPASS_KEY = 0;
const PREFIX_LEFT = 0;
const PREFIX_MID_HAS_NEXT = 0;
const PREFIX_MID_LAST = 0;
const PREFIX_END_HAS_NEXT = 0;
const PREFIX_END_LAST = 0;
const PREFIX_RIGHT = 0;
function __construct($iterator, $flags, $cachingIteratorFlags, $mode);
function key(): mixed;
function current(): mixed;
function getPrefix(): string;
function setPostfix($postfix): void;
function setPrefixPart($part, $value): void;
function getEntry(): string;
function getPostfix(): string;
}
class Reflection {
static function getModifierNames($modifiers): array;
}
/**
* @template TObject of object */
class ReflectionAttribute implements \Reflector {
const IS_INSTANCEOF = 0;
public string $name;
function getName(): string;
function getTarget(): int;
function isRepeated(): bool;
function getArguments(): array;
/**
* @return TObject */
function newInstance(): object;
function __toString(): string;
}
/**
* @template TObject of object */
class ReflectionClass implements \Reflector {
const IS_IMPLICIT_ABSTRACT = 0;
const IS_EXPLICIT_ABSTRACT = 0;
const IS_FINAL = 0;
const IS_READONLY = 0;
const SKIP_INITIALIZATION_ON_SERIALIZE = 0;
const SKIP_DESTRUCTOR = 0;
public string $name;
/**
* @param class-string<TObject>|TObject $objectOrClass */
function __construct($objectOrClass);
function __toString(): string;
function getName(): string;
function isInternal(): bool;
function isUserDefined(): bool;
function isAnonymous(): bool;
function isInstantiable(): bool;
function isCloneable(): bool;
function getFileName(): string|false;
function getStartLine(): int|false;
function getEndLine(): int|false;
function getDocComment(): string|false;
function getConstructor(): ?ReflectionMethod;
function hasMethod($name): bool;
function getMethod($name): ReflectionMethod;
/**
* @return list<ReflectionMethod> */
function getMethods($filter): array;
function hasProperty($name): bool;
function getProperty($name): ReflectionProperty;
/**
* @return list<ReflectionProperty> */
function getProperties($filter): array;
function hasConstant($name): bool;
function getConstants($filter): array;
function getReflectionConstants($filter): array;
function getConstant($name): mixed;
function getReflectionConstant($name): ReflectionClassConstant|false;
/**
* @return array<string, ReflectionClass> */
function getInterfaces(): array;
function getInterfaceNames(): array;
function isInterface(): bool;
function getTraits(): array;
function getTraitNames(): array;
function getTraitAliases(): array;
function isTrait(): bool;
function isEnum(): bool;
function isAbstract(): bool;
function isFinal(): bool;
function isReadOnly(): bool;
function getModifiers(): int;
function isInstance($object): bool;
/**
* @return TObject */
function newInstance(...$args): object;
/**
* @return TObject */
function newInstanceWithoutConstructor(): object;
/**
* @return TObject */
function newInstanceArgs(array $args): ?object;
function newLazyGhost(callable $initializer, $options): object;
function newLazyProxy(callable $factory, $options): object;
function resetAsLazyGhost($object, callable $initializer, $options): void;
function resetAsLazyProxy($object, callable $factory, $options): void;
function initializeLazyObject($object): object;
function isUninitializedLazyObject($object): bool;
function markLazyObjectAsInitialized($object): object;
function getLazyInitializer($object): ?callable;
function getParentClass(): ReflectionClass|false;
function isSubclassOf(ReflectionClass|string $class): bool;
function getStaticProperties(): array;
function getStaticPropertyValue($name, $default): mixed;
function setStaticPropertyValue($name, $value): void;
function getDefaultProperties(): array;
function isIterable(): bool;
function isIterateable(): bool;
function implementsInterface(ReflectionClass|string $interface): bool;
function getExtension(): ?ReflectionExtension;
function getExtensionName(): string|false;
function inNamespace(): bool;
function getNamespaceName(): string;
function getShortName(): string;
/**
* @template T of object
* @param class-string<T>|null $name
* @return list<ReflectionAttribute<T>> */
function getAttributes($name, $flags): array;
}
class ReflectionClassConstant implements \Reflector {
const IS_PUBLIC = 0;
const IS_PROTECTED = 0;
const IS_PRIVATE = 0;
const IS_FINAL = 0;
public string $name;
public string $class;
function __construct($class, $constant);
function __toString(): string;
function getName(): string;
function getValue(): mixed;
function isPublic(): bool;
function isPrivate(): bool;
function isProtected(): bool;
function isFinal(): bool;
function getModifiers(): int;
function getDeclaringClass(): ReflectionClass;
function getDocComment(): string|false;
/**
* @template T of object
* @param class-string<T>|null $name
* @return list<ReflectionAttribute<T>> */
function getAttributes($name, $flags): array;
function isEnumCase(): bool;
function isDeprecated(): bool;
function hasType(): bool;
function getType(): ?ReflectionType;
}
class ReflectionConstant implements \Reflector {
public string $name;
function __construct($name);
function getName(): string;
function getNamespaceName(): string;
function getShortName(): string;
function getValue(): mixed;
function isDeprecated(): bool;
function __toString(): string;
}
/**
* @template T of UnitEnum */
class ReflectionEnum extends \ReflectionClass {
function __construct($objectOrClass);
function hasCase($name): bool;
function getCase($name): ReflectionEnumUnitCase;
function getCases(): array;
function isBacked(): bool;
function getBackingType(): ?ReflectionNamedType;
}
class ReflectionEnumBackedCase extends \ReflectionEnumUnitCase {
function __construct($class, $constant);
function getBackingValue(): string|int;
}
class ReflectionEnumUnitCase extends \ReflectionClassConstant {
function __construct($class, $constant);
function getEnum(): ReflectionEnum;
function getValue(): UnitEnum;
}
class ReflectionException extends \Exception {

}
class ReflectionExtension implements \Reflector {
public string $name;
function __construct($name);
function __toString(): string;
function getName(): string;
function getVersion(): ?string;
function getFunctions(): array;
function getConstants(): array;
function getINIEntries(): array;
function getClasses(): array;
function getClassNames(): array;
function getDependencies(): array;
function info(): void;
function isPersistent(): bool;
function isTemporary(): bool;
}
class ReflectionFiber {
function __construct(Fiber $fiber);
function getFiber(): Fiber;
function getExecutingFile(): ?string;
function getExecutingLine(): ?int;
function getCallable(): callable;
function getTrace($options): array;
}
class ReflectionFunction extends \ReflectionFunctionAbstract {
const IS_DEPRECATED = 0;
function __construct(Closure|string $function);
function __toString(): string;
function isAnonymous(): bool;
function isDisabled(): bool;
function invoke(...$args): mixed;
function invokeArgs(array $args): mixed;
function getClosure(): Closure;
}
class ReflectionFunctionAbstract implements \Reflector {
public string $name;
function inNamespace(): bool;
function isClosure(): bool;
function isDeprecated(): bool;
function isInternal(): bool;
function isUserDefined(): bool;
function isGenerator(): bool;
function isVariadic(): bool;
function isStatic(): bool;
function getClosureThis(): ?object;
function getClosureScopeClass(): ?ReflectionClass;
function getClosureCalledClass(): ?ReflectionClass;
function getClosureUsedVariables(): array;
function getDocComment(): string|false;
function getEndLine(): int|false;
function getExtension(): ?ReflectionExtension;
function getExtensionName(): string|false;
function getFileName(): string|false;
function getName(): string;
function getNamespaceName(): string;
function getNumberOfParameters(): int;
function getNumberOfRequiredParameters(): int;
/**
* @return list<ReflectionParameter> */
function getParameters(): array;
function getShortName(): string;
function getStartLine(): int|false;
function getStaticVariables(): array;
function returnsReference(): bool;
function hasReturnType(): bool;
function getReturnType(): ?ReflectionType;
function hasTentativeReturnType(): bool;
function getTentativeReturnType(): ?ReflectionType;
/**
* @template T of object
* @param class-string<T>|null $name
* @return list<ReflectionAttribute<T>> */
function getAttributes($name, $flags): array;
}
class ReflectionGenerator {
function __construct(Generator $generator);
function getExecutingLine(): int;
function getExecutingFile(): string;
function getTrace($options): array;
function getFunction(): ReflectionFunctionAbstract;
function getThis(): ?object;
function getExecutingGenerator(): Generator;
function isClosed(): bool;
}
class ReflectionIntersectionType extends \ReflectionType {
function getTypes(): array;
}
class ReflectionMethod extends \ReflectionFunctionAbstract {
const IS_STATIC = 0;
const IS_PUBLIC = 0;
const IS_PROTECTED = 0;
const IS_PRIVATE = 0;
const IS_ABSTRACT = 0;
const IS_FINAL = 0;
public string $class;
function __construct($objectOrMethod, $method);
static function createFromMethodName($method): static;
function __toString(): string;
function isPublic(): bool;
function isPrivate(): bool;
function isProtected(): bool;
function isAbstract(): bool;
function isFinal(): bool;
function isConstructor(): bool;
function isDestructor(): bool;
function getClosure($object): Closure;
function getModifiers(): int;
function invoke($object, ...$args): mixed;
function invokeArgs($object, array $args): mixed;
function getDeclaringClass(): ReflectionClass;
function getPrototype(): ReflectionMethod;
function hasPrototype(): bool;
function setAccessible($accessible): void;
}
class ReflectionNamedType extends \ReflectionType {
function getName(): string;
function isBuiltin(): bool;
}
class ReflectionObject extends \ReflectionClass {
function __construct($object);
}
class ReflectionParameter implements \Reflector {
public string $name;
function __construct($function, $param);
function __toString(): string;
function getName(): string;
function isPassedByReference(): bool;
function canBePassedByValue(): bool;
function getDeclaringFunction(): ReflectionFunctionAbstract;
function getDeclaringClass(): ?ReflectionClass;
function getClass(): ?ReflectionClass;
function hasType(): bool;
function getType(): ?ReflectionType;
function isArray(): bool;
function isCallable(): bool;
function allowsNull(): bool;
function getPosition(): int;
function isOptional(): bool;
function isDefaultValueAvailable(): bool;
function getDefaultValue(): mixed;
function isDefaultValueConstant(): bool;
function getDefaultValueConstantName(): ?string;
function isVariadic(): bool;
function isPromoted(): bool;
/**
* @template T of object
* @param class-string<T>|null $name
* @return list<ReflectionAttribute<T>> */
function getAttributes($name, $flags): array;
}
class ReflectionProperty implements \Reflector {
const IS_STATIC = 0;
const IS_READONLY = 0;
const IS_PUBLIC = 0;
const IS_PROTECTED = 0;
const IS_PRIVATE = 0;
const IS_ABSTRACT = 0;
const IS_PROTECTED_SET = 0;
const IS_PRIVATE_SET = 0;
const IS_VIRTUAL = 0;
const IS_FINAL = 0;
public string $name;
public string $class;
function __construct($class, $property);
function __toString(): string;
function getName(): string;
function getValue($object): mixed;
function setValue($objectOrValue, $value): void;
function getRawValue($object): mixed;
function setRawValue($object, $value): void;
function setRawValueWithoutLazyInitialization($object, $value): void;
function skipLazyInitialization($object): void;
function isLazy($object): bool;
function isInitialized($object): bool;
function isPublic(): bool;
function isPrivate(): bool;
function isProtected(): bool;
function isPrivateSet(): bool;
function isProtectedSet(): bool;
function isStatic(): bool;
function isReadOnly(): bool;
function isDefault(): bool;
function isDynamic(): bool;
function isAbstract(): bool;
function isVirtual(): bool;
function isPromoted(): bool;
function getModifiers(): int;
function getDeclaringClass(): ReflectionClass;
function getDocComment(): string|false;
function setAccessible($accessible): void;
function getType(): ?ReflectionType;
function getSettableType(): ?ReflectionType;
function hasType(): bool;
function hasDefaultValue(): bool;
function getDefaultValue(): mixed;
/**
* @template T of object
* @param class-string<T>|null $name
* @return list<ReflectionAttribute<T>> */
function getAttributes($name, $flags): array;
function hasHooks(): bool;
function getHooks(): array;
function hasHook(PropertyHookType $type): bool;
function getHook(PropertyHookType $type): ?ReflectionMethod;
function isFinal(): bool;
}
class ReflectionReference {
static function fromArrayElement(array $array, $key): ?ReflectionReference;
function getId(): string;
}
class ReflectionType implements \Stringable {
function allowsNull(): bool;
function __toString(): string;
}
class ReflectionUnionType extends \ReflectionType {
function getTypes(): array;
}
class ReflectionZendExtension implements \Reflector {
public string $name;
function __construct($name);
function __toString(): string;
function getName(): string;
function getVersion(): string;
function getAuthor(): string;
function getURL(): string;
function getCopyright(): string;
}
interface Reflector extends \Stringable {

}
class RegexIterator extends \FilterIterator {
const USE_KEY = 0;
const INVERT_MATCH = 0;
const MATCH = 0;
const GET_MATCH = 0;
const ALL_MATCHES = 0;
const SPLIT = 0;
const REPLACE = 0;
public ?string $replacement;
function __construct(Iterator $iterator, $pattern, $mode, $flags, $pregFlags);
function accept(): bool;
function getMode(): int;
function setMode($mode): void;
function getFlags(): int;
function setFlags($flags): void;
function getRegex(): string;
function getPregFlags(): int;
function setPregFlags($pregFlags): void;
}
class RequestParseBodyException extends \Exception {

}
class ResourceBundle implements \Countable, \IteratorAggregate {
function __construct($locale, $bundle, $fallback);
static function create($locale, $bundle, $fallback): ?ResourceBundle;
function get($index, $fallback): ResourceBundle|array|string|int|null;
function count(): int;
static function getLocales($bundle): array|false;
function getErrorCode(): int;
function getErrorMessage(): string;
function getIterator(): Iterator;
}
class ReturnTypeWillChange {
function __construct();
}
enum RoundingMode {
case HalfAwayFromZero;
case HalfTowardsZero;
case HalfEven;
case HalfOdd;
case TowardsZero;
case AwayFromZero;
case NegativeInfinity;
case PositiveInfinity;
public string $name;
static function cases(): array;
}
class RuntimeException extends \Exception {

}
class SQLite3 {
const OK = 0;
const DENY = 0;
const IGNORE = 0;
const CREATE_INDEX = 0;
const CREATE_TABLE = 0;
const CREATE_TEMP_INDEX = 0;
const CREATE_TEMP_TABLE = 0;
const CREATE_TEMP_TRIGGER = 0;
const CREATE_TEMP_VIEW = 0;
const CREATE_TRIGGER = 0;
const CREATE_VIEW = 0;
const DELETE = 0;
const DROP_INDEX = 0;
const DROP_TABLE = 0;
const DROP_TEMP_INDEX = 0;
const DROP_TEMP_TABLE = 0;
const DROP_TEMP_TRIGGER = 0;
const DROP_TEMP_VIEW = 0;
const DROP_TRIGGER = 0;
const DROP_VIEW = 0;
const INSERT = 0;
const PRAGMA = 0;
const READ = 0;
const SELECT = 0;
const TRANSACTION = 0;
const UPDATE = 0;
const ATTACH = 0;
const DETACH = 0;
const ALTER_TABLE = 0;
const REINDEX = 0;
const ANALYZE = 0;
const CREATE_VTABLE = 0;
const DROP_VTABLE = 0;
const FUNCTION = 0;
const SAVEPOINT = 0;
const COPY = 0;
const RECURSIVE = 0;
function __construct($filename, $flags, $encryptionKey);
function open($filename, $flags, $encryptionKey): void;
function close(): bool;
static function version(): array;
function lastInsertRowID(): int;
function lastErrorCode(): int;
function lastExtendedErrorCode(): int;
function lastErrorMsg(): string;
function changes(): int;
function busyTimeout($milliseconds): bool;
function loadExtension($name): bool;
function backup(SQLite3 $destination, $sourceDatabase, $destinationDatabase): bool;
static function escapeString($string): string;
function prepare($query): SQLite3Stmt|false;
function exec($query): bool;
function query($query): SQLite3Result|false;
function querySingle($query, $entireRow): mixed;
function createFunction($name, callable $callback, $argCount, $flags): bool;
function createAggregate($name, callable $stepCallback, callable $finalCallback, $argCount): bool;
function createCollation($name, callable $callback): bool;
function openBlob($table, $column, $rowid, $database, $flags);
function enableExceptions($enable): bool;
function enableExtendedResultCodes($enable): bool;
function setAuthorizer(?callable $callback): bool;
}
class SQLite3Exception extends \Exception {

}
class SQLite3Result {
function numColumns(): int;
function columnName($column): string|false;
function columnType($column): int|false;
function fetchArray($mode): array|false;
function reset(): bool;
function finalize(): true;
}
class SQLite3Stmt {
function bindParam($param, mixed &$var, $type): bool;
function bindValue($param, $value, $type): bool;
function clear(): bool;
function close(): true;
function execute(): SQLite3Result|false;
function getSQL($expand): string|false;
function paramCount(): int;
function readOnly(): bool;
function reset(): bool;
}
interface SeekableIterator extends \Iterator {
function seek($offset): void;
}
class SensitiveParameter {
function __construct();
}
class SensitiveParameterValue {
function __construct($value);
function getValue(): mixed;
function __debugInfo(): array;
}
interface Serializable {
function serialize();
function unserialize($data);
}
class SessionHandler implements \SessionHandlerInterface, \SessionIdInterface {
function open($path, $name): bool;
function close(): bool;
function read($id): string|false;
function write($id, $data): bool;
function destroy($id): bool;
function gc($max_lifetime): int|false;
function create_sid(): string;
}
interface SessionHandlerInterface {
function open($path, $name): bool;
function close(): bool;
function read($id): string|false;
function write($id, $data): bool;
function destroy($id): bool;
function gc($max_lifetime): int|false;
}
interface SessionIdInterface {
function create_sid(): string;
}
interface SessionUpdateTimestampHandlerInterface {
function validateId($id): bool;
function updateTimestamp($id, $data): bool;
}
class Shmop {

}
class SimpleXMLElement implements \Countable, \RecursiveIterator, \Stringable {
function xpath($expression): array|false|null;
function registerXPathNamespace($prefix, $namespace): bool;
function asXML($filename): string|bool;
function saveXML($filename): string|bool;
function getNamespaces($recursive): array;
function getDocNamespaces($recursive, $fromRoot): array|false;
function children($namespaceOrPrefix, $isPrefix): ?SimpleXMLElement;
function attributes($namespaceOrPrefix, $isPrefix): ?SimpleXMLElement;
function __construct($data, $options, $dataIsURL, $namespaceOrPrefix, $isPrefix);
function addChild($qualifiedName, $value, $namespace): ?SimpleXMLElement;
function addAttribute($qualifiedName, $value, $namespace): void;
function getName(): string;
function __toString(): string;
function __debugInfo(): ?array;
function count(): int;
function rewind(): void;
function valid(): bool;
/**
* @return SimpleXMLElement */
function current(): SimpleXMLElement;
function key(): string;
function next(): void;
function hasChildren(): bool;
function getChildren(): ?SimpleXMLElement;
}
class SimpleXMLIterator extends \SimpleXMLElement {

}
class Socket {

}
class SodiumException extends \Exception {

}
/**
* @template TValue
* @implements Iterator<int, TValue>
* @implements ArrayAccess<int, TValue> */
class SplDoublyLinkedList implements \ArrayAccess, \Countable, \Iterator, \Serializable {
const IT_MODE_LIFO = 0;
const IT_MODE_FIFO = 0;
const IT_MODE_DELETE = 0;
const IT_MODE_KEEP = 0;
function add($index, $value): void;
/**
* @return TValue */
function pop(): mixed;
/**
* @return TValue */
function shift(): mixed;
function push($value): void;
function unshift($value): void;
/**
* @return TValue */
function top(): mixed;
/**
* @return TValue */
function bottom(): mixed;
function __debugInfo(): array;
function count(): int;
function isEmpty(): bool;
function setIteratorMode($mode): int;
function getIteratorMode(): int;
function offsetExists($index): bool;
/**
* @return TValue */
function offsetGet($index): mixed;
function offsetSet($index, $value): void;
function offsetUnset($index): void;
function rewind(): void;
/**
* @return TValue */
function current(): mixed;
function key(): int;
function prev(): void;
function next(): void;
function valid(): bool;
function unserialize($data): void;
function serialize(): string;
function __serialize(): array;
function __unserialize(array $data): void;
}
class SplFileInfo implements \Stringable {
function __construct($filename);
function getPath(): string;
function getFilename(): string;
function getExtension(): string;
function getBasename($suffix): string;
function getPathname(): string;
function getPerms(): int|false;
function getInode(): int|false;
function getSize(): int|false;
function getOwner(): int|false;
function getGroup(): int|false;
function getATime(): int|false;
function getMTime(): int|false;
function getCTime(): int|false;
function getType(): string|false;
function isWritable(): bool;
function isReadable(): bool;
function isExecutable(): bool;
function isFile(): bool;
function isDir(): bool;
function isLink(): bool;
function getLinkTarget(): string|false;
function getRealPath(): string|false;
function getFileInfo($class): SplFileInfo;
function getPathInfo($class): ?SplFileInfo;
function openFile($mode, $useIncludePath, $context): SplFileObject;
function setFileClass($class): void;
function setInfoClass($class): void;
function __toString(): string;
function __debugInfo(): array;
function _bad_state_ex(): void;
}
class SplFileObject extends \SplFileInfo implements \RecursiveIterator, \SeekableIterator {
const DROP_NEW_LINE = 0;
const READ_AHEAD = 0;
const SKIP_EMPTY = 0;
const READ_CSV = 0;
function __construct($filename, $mode, $useIncludePath, $context);
function rewind(): void;
function eof(): bool;
function valid(): bool;
function fgets(): string;
function fread($length): string|false;
function fgetcsv($separator, $enclosure, $escape): array|false;
function fputcsv(array $fields, $separator, $enclosure, $escape, $eol): int|false;
function setCsvControl($separator, $enclosure, $escape): void;
function getCsvControl(): array;
function flock($operation, &$wouldBlock): bool;
function fflush(): bool;
function ftell(): int|false;
function fseek($offset, $whence): int;
function fgetc(): string|false;
function fpassthru(): int;
function fscanf($format, mixed &...$vars): array|int|null;
function fwrite($data, $length): int|false;
function fstat(): array;
function ftruncate($size): bool;
function current(): array|string|false;
function key(): int;
function next(): void;
function setFlags($flags): void;
function getFlags(): int;
function setMaxLineLen($maxLength): void;
function getMaxLineLen(): int;
function hasChildren(): false;
function getChildren(): null;
function seek($line): void;
function getCurrentLine(): string;
function __toString(): string;
}
/**
* @template TValue
* @implements IteratorAggregate<int, TValue>
* @implements ArrayAccess<int, TValue> */
class SplFixedArray implements \ArrayAccess, \Countable, \IteratorAggregate, \JsonSerializable {
function __construct($size);
function __wakeup(): void;
function __serialize(): array;
function __unserialize(array $data): void;
function count(): int;
function toArray(): array;
static function fromArray(array $array, $preserveKeys): SplFixedArray;
function getSize(): int;
function setSize($size): true;
function offsetExists($index): bool;
/**
* @return TValue */
function offsetGet($index): mixed;
function offsetSet($index, $value): void;
function offsetUnset($index): void;
function getIterator(): Iterator;
function jsonSerialize(): array;
}
class SplHeap implements \Countable, \Iterator {
function extract(): mixed;
function insert($value): true;
function top(): mixed;
function count(): int;
function isEmpty(): bool;
function rewind(): void;
function current(): mixed;
function key(): int;
function next(): void;
function valid(): bool;
function recoverFromCorruption(): true;
function compare($value1, $value2): int;
function isCorrupted(): bool;
function __debugInfo(): array;
}
class SplMaxHeap extends \SplHeap {
function compare($value1, $value2): int;
}
class SplMinHeap extends \SplHeap {
function compare($value1, $value2): int;
}
/**
* @template TObject of object
* @template TValue
* @implements Iterator<int, TObject>
* @implements ArrayAccess<TObject, TValue> */
class SplObjectStorage implements \ArrayAccess, \Countable, \Iterator, \SeekableIterator, \Serializable {
function attach($object, $info): void;
function detach($object): void;
function contains($object): bool;
function addAll(SplObjectStorage $storage): int;
function removeAll(SplObjectStorage $storage): int;
function removeAllExcept(SplObjectStorage $storage): int;
/**
* @return TValue */
function getInfo(): mixed;
function setInfo($info): void;
function count($mode): int;
function rewind(): void;
function valid(): bool;
function key(): int;
/**
* @return TObject */
function current(): object;
function next(): void;
function seek($offset): void;
function unserialize($data): void;
function serialize(): string;
function offsetExists($object): bool;
/**
* @return TValue */
function offsetGet($object): mixed;
function offsetSet($object, $info): void;
function offsetUnset($object): void;
function getHash($object): string;
function __serialize(): array;
function __unserialize(array $data): void;
function __debugInfo(): array;
}
interface SplObserver {
function update(SplSubject $subject): void;
}
class SplPriorityQueue implements \Countable, \Iterator {
const EXTR_BOTH = 0;
const EXTR_PRIORITY = 0;
const EXTR_DATA = 0;
function compare($priority1, $priority2): int;
function insert($value, $priority): true;
function setExtractFlags($flags): int;
function top(): mixed;
function extract(): mixed;
function count(): int;
function isEmpty(): bool;
function rewind(): void;
function current(): mixed;
function key(): int;
function next(): void;
function valid(): bool;
function recoverFromCorruption(): true;
function isCorrupted(): bool;
function getExtractFlags(): int;
function __debugInfo(): array;
}
/**
* @template TValue
* @extends SplDoublyLinkedList<TValue> */
class SplQueue extends \SplDoublyLinkedList {
function enqueue($value): void;
/**
* @return TValue */
function dequeue(): mixed;
}
/**
* @template TValue
* @extends SplDoublyLinkedList<TValue> */
class SplStack extends \SplDoublyLinkedList {

}
interface SplSubject {
function attach(SplObserver $observer): void;
function detach(SplObserver $observer): void;
function notify(): void;
}
class SplTempFileObject extends \SplFileObject {
function __construct($maxMemory);
}
class Spoofchecker {
const SINGLE_SCRIPT_CONFUSABLE = 0;
const MIXED_SCRIPT_CONFUSABLE = 0;
const WHOLE_SCRIPT_CONFUSABLE = 0;
const ANY_CASE = 0;
const SINGLE_SCRIPT = 0;
const INVISIBLE = 0;
const CHAR_LIMIT = 0;
const ASCII = 0;
const HIGHLY_RESTRICTIVE = 0;
const MODERATELY_RESTRICTIVE = 0;
const MINIMALLY_RESTRICTIVE = 0;
const UNRESTRICTIVE = 0;
const SINGLE_SCRIPT_RESTRICTIVE = 0;
const MIXED_NUMBERS = 0;
const HIDDEN_OVERLAY = 0;
const IGNORE_SPACE = 0;
const CASE_INSENSITIVE = 0;
const ADD_CASE_MAPPINGS = 0;
const SIMPLE_CASE_INSENSITIVE = 0;
function __construct();
function isSuspicious($string, &$errorCode): bool;
function areConfusable($string1, $string2, &$errorCode): bool;
function setAllowedLocales($locales): void;
function setChecks($checks): void;
function setRestrictionLevel($level): void;
function setAllowedChars($pattern, $patternOptions): void;
}
class StreamBucket {
public $bucket;
public string $data;
public int $datalen;
public int $dataLength;
}
interface Stringable {
function __toString(): string;
}
class SysvMessageQueue {

}
class SysvSemaphore {

}
class SysvSharedMemory {

}
interface Throwable extends \Stringable {
function getMessage(): string;
function getCode();
function getFile(): string;
function getLine(): int;
function getTrace(): array;
function getPrevious(): ?Throwable;
function getTraceAsString(): string;
}
class Transliterator {
const FORWARD = 0;
const REVERSE = 0;
public string $id;
static function create($id, $direction): ?Transliterator;
static function createFromRules($rules, $direction): ?Transliterator;
function createInverse(): ?Transliterator;
static function listIDs(): array|false;
function transliterate($string, $start, $end): string|false;
function getErrorCode(): int|false;
function getErrorMessage(): string|false;
}
/**
* @template TKey
* @template TValue */
interface Traversable {

}
class TypeError extends \Error {

}
class UConverter {
const REASON_UNASSIGNED = 0;
const REASON_ILLEGAL = 0;
const REASON_IRREGULAR = 0;
const REASON_RESET = 0;
const REASON_CLOSE = 0;
const REASON_CLONE = 0;
const UNSUPPORTED_CONVERTER = 0;
const SBCS = 0;
const DBCS = 0;
const MBCS = 0;
const LATIN_1 = 0;
const UTF8 = 0;
const UTF16_BigEndian = 0;
const UTF16_LittleEndian = 0;
const UTF32_BigEndian = 0;
const UTF32_LittleEndian = 0;
const EBCDIC_STATEFUL = 0;
const ISO_2022 = 0;
const LMBCS_1 = 0;
const LMBCS_2 = 0;
const LMBCS_3 = 0;
const LMBCS_4 = 0;
const LMBCS_5 = 0;
const LMBCS_6 = 0;
const LMBCS_8 = 0;
const LMBCS_11 = 0;
const LMBCS_16 = 0;
const LMBCS_17 = 0;
const LMBCS_18 = 0;
const LMBCS_19 = 0;
const LMBCS_LAST = 0;
const HZ = 0;
const SCSU = 0;
const ISCII = 0;
const US_ASCII = 0;
const UTF7 = 0;
const BOCU1 = 0;
const UTF16 = 0;
const UTF32 = 0;
const CESU8 = 0;
const IMAP_MAILBOX = 0;
function __construct($destination_encoding, $source_encoding);
function convert($str, $reverse): string|false;
function fromUCallback($reason, array $source, $codePoint, &$error): array|string|int|null;
static function getAliases($name): array|false|null;
static function getAvailable(): array;
function getDestinationEncoding(): string|false|null;
function getDestinationType(): int|false|null;
function getErrorCode(): int;
function getErrorMessage(): ?string;
function getSourceEncoding(): string|false|null;
function getSourceType(): int|false|null;
static function getStandards(): ?array;
function getSubstChars(): string|false|null;
static function reasonText($reason): string;
function setDestinationEncoding($encoding): bool;
function setSourceEncoding($encoding): bool;
function setSubstChars($chars): bool;
function toUCallback($reason, $source, $codeUnits, &$error): array|string|int|null;
static function transcode($str, $toEncoding, $fromEncoding, ?array $options): string|false;
}
class UnderflowException extends \RuntimeException {

}
class UnexpectedValueException extends \RuntimeException {

}
class UnhandledMatchError extends \Error {

}
/**
* @property-read string $name */
interface UnitEnum {
/**
* @return list<static> */
static function cases(): array;
}
class ValueError extends \Error {

}
/**
* @template TObject of object
* @template TValue
* @implements ArrayAccess<TObject, TValue>
* @implements IteratorAggregate<TObject, TValue> */
class WeakMap implements \ArrayAccess, \Countable, \IteratorAggregate {
/**
* @return TValue */
function offsetGet($object): mixed;
function offsetSet($object, $value): void;
function offsetExists($object): bool;
function offsetUnset($object): void;
function count(): int;
function getIterator(): Iterator;
}
/**
* @template TObject of object */
class WeakReference {
function __construct();
/**
* @template T of object
* @param T $object
* @return WeakReference<T> */
static function create($object): WeakReference;
/**
* @return TObject|null */
function get(): ?object;
}
class XMLParser {

}
class XMLReader {
const NONE = 0;
const ELEMENT = 0;
const ATTRIBUTE = 0;
const TEXT = 0;
const CDATA = 0;
const ENTITY_REF = 0;
const ENTITY = 0;
const PI = 0;
const COMMENT = 0;
const DOC = 0;
const DOC_TYPE = 0;
const DOC_FRAGMENT = 0;
const NOTATION = 0;
const WHITESPACE = 0;
const SIGNIFICANT_WHITESPACE = 0;
const END_ELEMENT = 0;
const END_ENTITY = 0;
const XML_DECLARATION = 0;
const LOADDTD = 0;
const DEFAULTATTRS = 0;
const VALIDATE = 0;
const SUBST_ENTITIES = 0;
public int $attributeCount;
public string $baseURI;
public int $depth;
public bool $hasAttributes;
public bool $hasValue;
public bool $isDefault;
public bool $isEmptyElement;
public string $localName;
public string $name;
public string $namespaceURI;
public int $nodeType;
public string $prefix;
public string $value;
public string $xmlLang;
function close(): true;
function getAttribute($name): ?string;
function getAttributeNo($index): ?string;
function getAttributeNs($name, $namespace): ?string;
function getParserProperty($property): bool;
function isValid(): bool;
function lookupNamespace($prefix): ?string;
function moveToAttribute($name): bool;
function moveToAttributeNo($index): bool;
function moveToAttributeNs($name, $namespace): bool;
function moveToElement(): bool;
function moveToFirstAttribute(): bool;
function moveToNextAttribute(): bool;
function read(): bool;
function next($name): bool;
static function open($uri, $encoding, $flags);
static function fromUri($uri, $encoding, $flags): static;
static function fromStream($stream, $encoding, $flags, $documentUri): static;
function readInnerXml(): string;
function readOuterXml(): string;
function readString(): string;
function setSchema($filename): bool;
function setParserProperty($property, $value): bool;
function setRelaxNGSchema($filename): bool;
function setRelaxNGSchemaSource($source): bool;
static function XML($source, $encoding, $flags);
static function fromString($source, $encoding, $flags): static;
function expand(?DOMNode $baseNode): DOMNode|false;
}
class XMLWriter {
function openUri($uri): bool;
static function toUri($uri): static;
function openMemory(): bool;
static function toMemory(): static;
static function toStream($stream): static;
function setIndent($enable): bool;
function setIndentString($indentation): bool;
function startComment(): bool;
function endComment(): bool;
function startAttribute($name): bool;
function endAttribute(): bool;
function writeAttribute($name, $value): bool;
function startAttributeNs($prefix, $name, $namespace): bool;
function writeAttributeNs($prefix, $name, $namespace, $value): bool;
function startElement($name): bool;
function endElement(): bool;
function fullEndElement(): bool;
function startElementNs($prefix, $name, $namespace): bool;
function writeElement($name, $content): bool;
function writeElementNs($prefix, $name, $namespace, $content): bool;
function startPi($target): bool;
function endPi(): bool;
function writePi($target, $content): bool;
function startCdata(): bool;
function endCdata(): bool;
function writeCdata($content): bool;
function text($content): bool;
function writeRaw($content): bool;
function startDocument($version, $encoding, $standalone): bool;
function endDocument(): bool;
function writeComment($content): bool;
function startDtd($qualifiedName, $publicId, $systemId): bool;
function endDtd(): bool;
function writeDtd($name, $publicId, $systemId, $content): bool;
function startDtdElement($qualifiedName): bool;
function endDtdElement(): bool;
function writeDtdElement($name, $content): bool;
function startDtdAttlist($name): bool;
function endDtdAttlist(): bool;
function writeDtdAttlist($name, $content): bool;
function startDtdEntity($name, $isParam): bool;
function endDtdEntity(): bool;
function writeDtdEntity($name, $content, $isParam, $publicId, $systemId, $notationData): bool;
function outputMemory($flush): string;
function flush($empty): string|int;
}
class XSLTProcessor {
public bool $doXInclude;
public bool $cloneDocument;
public int $maxTemplateDepth;
public int $maxTemplateVars;
function importStylesheet($stylesheet): bool;
function transformToDoc($document, $returnClass): object|false;
function transformToUri($document, $uri): int;
function transformToXml($document): string|false|null;
function setParameter($namespace, array|string $name, $value): bool;
function getParameter($namespace, $name): string|false;
function removeParameter($namespace, $name): bool;
function hasExsltSupport(): bool;
function registerPHPFunctions(array|string|null $functions): void;
function registerPHPFunctionNS($namespaceURI, $name, callable $callable): void;
function setProfiling($filename): true;
function setSecurityPrefs($preferences): int;
function getSecurityPrefs(): int;
}
class ZipArchive implements \Countable {
const CREATE = 0;
const EXCL = 0;
const CHECKCONS = 0;
const OVERWRITE = 0;
const RDONLY = 0;
const FL_NOCASE = 0;
const FL_NODIR = 0;
const FL_COMPRESSED = 0;
const FL_UNCHANGED = 0;
const FL_RECOMPRESS = 0;
const FL_ENCRYPTED = 0;
const FL_OVERWRITE = 0;
const FL_LOCAL = 0;
const FL_CENTRAL = 0;
const FL_ENC_GUESS = 0;
const FL_ENC_RAW = 0;
const FL_ENC_STRICT = 0;
const FL_ENC_UTF_8 = 0;
const FL_ENC_CP437 = 0;
const FL_OPEN_FILE_NOW = 0;
const CM_DEFAULT = 0;
const CM_STORE = 0;
const CM_SHRINK = 0;
const CM_REDUCE_1 = 0;
const CM_REDUCE_2 = 0;
const CM_REDUCE_3 = 0;
const CM_REDUCE_4 = 0;
const CM_IMPLODE = 0;
const CM_DEFLATE = 0;
const CM_DEFLATE64 = 0;
const CM_PKWARE_IMPLODE = 0;
const CM_BZIP2 = 0;
const CM_LZMA = 0;
const CM_LZMA2 = 0;
const CM_ZSTD = 0;
const CM_XZ = 0;
const CM_TERSE = 0;
const CM_LZ77 = 0;
const CM_WAVPACK = 0;
const CM_PPMD = 0;
const ER_OK = 0;
const ER_MULTIDISK = 0;
const ER_RENAME = 0;
const ER_CLOSE = 0;
const ER_SEEK = 0;
const ER_READ = 0;
const ER_WRITE = 0;
const ER_CRC = 0;
const ER_ZIPCLOSED = 0;
const ER_NOENT = 0;
const ER_EXISTS = 0;
const ER_OPEN = 0;
const ER_TMPOPEN = 0;
const ER_ZLIB = 0;
const ER_MEMORY = 0;
const ER_CHANGED = 0;
const ER_COMPNOTSUPP = 0;
const ER_EOF = 0;
const ER_INVAL = 0;
const ER_NOZIP = 0;
const ER_INTERNAL = 0;
const ER_INCONS = 0;
const ER_REMOVE = 0;
const ER_DELETED = 0;
const ER_ENCRNOTSUPP = 0;
const ER_RDONLY = 0;
const ER_NOPASSWD = 0;
const ER_WRONGPASSWD = 0;
const ER_OPNOTSUPP = 0;
const ER_INUSE = 0;
const ER_TELL = 0;
const ER_COMPRESSED_DATA = 0;
const ER_CANCELLED = 0;
const ER_DATA_LENGTH = 0;
const ER_NOT_ALLOWED = 0;
const ER_TRUNCATED_ZIP = 0;
const AFL_RDONLY = 0;
const AFL_IS_TORRENTZIP = 0;
const AFL_WANT_TORRENTZIP = 0;
const AFL_CREATE_OR_KEEP_FILE_FOR_EMPTY_ARCHIVE = 0;
const OPSYS_DOS = 0;
const OPSYS_AMIGA = 0;
const OPSYS_OPENVMS = 0;
const OPSYS_UNIX = 0;
const OPSYS_VM_CMS = 0;
const OPSYS_ATARI_ST = 0;
const OPSYS_OS_2 = 0;
const OPSYS_MACINTOSH = 0;
const OPSYS_Z_SYSTEM = 0;
const OPSYS_CPM = 0;
const OPSYS_WINDOWS_NTFS = 0;
const OPSYS_MVS = 0;
const OPSYS_VSE = 0;
const OPSYS_ACORN_RISC = 0;
const OPSYS_VFAT = 0;
const OPSYS_ALTERNATE_MVS = 0;
const OPSYS_BEOS = 0;
const OPSYS_TANDEM = 0;
const OPSYS_OS_400 = 0;
const OPSYS_OS_X = 0;
const OPSYS_DEFAULT = 0;
const EM_NONE = 0;
const EM_TRAD_PKWARE = 0;
const EM_AES_128 = 0;
const EM_AES_192 = 0;
const EM_AES_256 = 0;
const EM_UNKNOWN = 0;
const LIBZIP_VERSION = 0;
const LENGTH_TO_END = 0;
const LENGTH_UNCHECKED = 0;
public int $lastId;
public int $status;
public int $statusSys;
public int $numFiles;
public string $filename;
public string $comment;
function open($filename, $flags): int|bool;
function setPassword($password): bool;
function close(): bool;
function count(): int;
function getStatusString(): string;
function clearError(): void;
function addEmptyDir($dirname, $flags): bool;
function addFromString($name, $content, $flags): bool;
function addFile($filepath, $entryname, $start, $length, $flags): bool;
function replaceFile($filepath, $index, $start, $length, $flags): bool;
function addGlob($pattern, $flags, array $options): array|false;
function addPattern($pattern, $path, array $options): array|false;
function renameIndex($index, $new_name): bool;
function renameName($name, $new_name): bool;
function setArchiveComment($comment): bool;
function getArchiveComment($flags): string|false;
function setArchiveFlag($flag, $value): bool;
function getArchiveFlag($flag, $flags): int;
function setCommentIndex($index, $comment): bool;
function setCommentName($name, $comment): bool;
function setMtimeIndex($index, $timestamp, $flags): bool;
function setMtimeName($name, $timestamp, $flags): bool;
function getCommentIndex($index, $flags): string|false;
function getCommentName($name, $flags): string|false;
function deleteIndex($index): bool;
function deleteName($name): bool;
function statName($name, $flags): array|false;
function statIndex($index, $flags): array|false;
function locateName($name, $flags): int|false;
function getNameIndex($index, $flags): string|false;
function unchangeArchive(): bool;
function unchangeAll(): bool;
function unchangeIndex($index): bool;
function unchangeName($name): bool;
function extractTo($pathto, array|string|null $files): bool;
function getFromName($name, $len, $flags): string|false;
function getFromIndex($index, $len, $flags): string|false;
function getStreamIndex($index, $flags);
function getStreamName($name, $flags);
function getStream($name);
function setExternalAttributesName($name, $opsys, $attr, $flags): bool;
function setExternalAttributesIndex($index, $opsys, $attr, $flags): bool;
function getExternalAttributesName($name, &$opsys, &$attr, $flags): bool;
function getExternalAttributesIndex($index, &$opsys, &$attr, $flags): bool;
function setCompressionName($name, $method, $compflags): bool;
function setCompressionIndex($index, $method, $compflags): bool;
function setEncryptionName($name, $method, $password): bool;
function setEncryptionIndex($index, $method, $password): bool;
function registerProgressCallback($rate, callable $callback): bool;
function registerCancelCallback(callable $callback): bool;
static function isCompressionMethodSupported($method, $enc): bool;
static function isEncryptionMethodSupported($method, $enc): bool;
}
class __PHP_Incomplete_Class {

}
class DOMException extends \Exception {
public $code;
}
class finfo {
function __construct($flags, $magic_database);
function file($filename, $flags, $context): string|false;
function buffer($string, $flags, $context): string|false;
function set_flags($flags): true;
}
class php_user_filter {
public string $filtername;
public mixed $params;
public $stream;
function filter($in, $out, &$consumed, $closing): int;
function onCreate(): bool;
function onClose(): void;
}
class stdClass {

}
}
namespace BcMath {
class Number implements \Stringable {
public string $value;
public int $scale;
function __construct($num);
function add(BcMath\Number|string|int $num, $scale): BcMath\Number;
function sub(BcMath\Number|string|int $num, $scale): BcMath\Number;
function mul(BcMath\Number|string|int $num, $scale): BcMath\Number;
function div(BcMath\Number|string|int $num, $scale): BcMath\Number;
function mod(BcMath\Number|string|int $num, $scale): BcMath\Number;
function divmod(BcMath\Number|string|int $num, $scale): array;
function powmod(BcMath\Number|string|int $exponent, BcMath\Number|string|int $modulus, $scale): BcMath\Number;
function pow(BcMath\Number|string|int $exponent, $scale): BcMath\Number;
function sqrt($scale): BcMath\Number;
function floor(): BcMath\Number;
function ceil(): BcMath\Number;
function round($precision, RoundingMode $mode): BcMath\Number;
function compare(BcMath\Number|string|int $num, $scale): int;
function __toString(): string;
function __serialize(): array;
function __unserialize(array $data): void;
}
}
namespace Dom {
function import_simplexml($node): Dom\Attr|Dom\Element {}
enum AdjacentPosition {
case BeforeBegin;
case AfterBegin;
case BeforeEnd;
case AfterEnd;
public string $name;
public string $value;
static function cases(): array;
static function from($value): static;
static function tryFrom($value): ?static;
}
class Attr extends \Dom\Node {
public ?string $namespaceURI;
public ?string $prefix;
public string $localName;
public string $name;
public string $value;
public ?Dom\Element $ownerElement;
public bool $specified;
function isId(): bool;
function rename($namespaceURI, $qualifiedName): void;
}
class CDATASection extends \Dom\Text {

}
class CharacterData extends \Dom\Node implements \Dom\ChildNode {
public ?Dom\Element $previousElementSibling;
public ?Dom\Element $nextElementSibling;
public string $data;
public int $length;
function substringData($offset, $count): string;
function appendData($data): void;
function insertData($offset, $data): void;
function deleteData($offset, $count): void;
function replaceData($offset, $count, $data): void;
function remove(): void;
function before(Dom\Node|string ...$nodes): void;
function after(Dom\Node|string ...$nodes): void;
function replaceWith(Dom\Node|string ...$nodes): void;
}
interface ChildNode {
function remove(): void;
function before(Dom\Node|string ...$nodes): void;
function after(Dom\Node|string ...$nodes): void;
function replaceWith(Dom\Node|string ...$nodes): void;
}
class Comment extends \Dom\CharacterData {

}
class Document extends \Dom\Node implements \Dom\ParentNode {
public Dom\Implementation $implementation;
public string $URL;
public string $documentURI;
public string $characterSet;
public string $charset;
public string $inputEncoding;
public ?Dom\DocumentType $doctype;
public ?Dom\Element $documentElement;
public ?Dom\Element $firstElementChild;
public ?Dom\Element $lastElementChild;
public int $childElementCount;
public ?Dom\HTMLElement $body;
public ?Dom\HTMLElement $head;
public string $title;
function getElementsByTagName($qualifiedName): Dom\HTMLCollection;
function getElementsByTagNameNS($namespace, $localName): Dom\HTMLCollection;
function createElement($localName): Dom\Element;
function createElementNS($namespace, $qualifiedName): Dom\Element;
function createDocumentFragment(): Dom\DocumentFragment;
function createTextNode($data): Dom\Text;
function createCDATASection($data): Dom\CDATASection;
function createComment($data): Dom\Comment;
function createProcessingInstruction($target, $data): Dom\ProcessingInstruction;
function importNode(?Dom\Node $node, $deep): Dom\Node;
function adoptNode(Dom\Node $node): Dom\Node;
function createAttribute($localName): Dom\Attr;
function createAttributeNS($namespace, $qualifiedName): Dom\Attr;
function getElementById($elementId): ?Dom\Element;
function registerNodeClass($baseClass, $extendedClass): void;
function schemaValidate($filename, $flags): bool;
function schemaValidateSource($source, $flags): bool;
function relaxNgValidate($filename): bool;
function relaxNgValidateSource($source): bool;
function append(Dom\Node|string ...$nodes): void;
function prepend(Dom\Node|string ...$nodes): void;
function replaceChildren(Dom\Node|string ...$nodes): void;
function importLegacyNode(DOMNode $node, $deep): Dom\Node;
function querySelector($selectors): ?Dom\Element;
function querySelectorAll($selectors): Dom\NodeList;
}
class DocumentFragment extends \Dom\Node implements \Dom\ParentNode {
public ?Dom\Element $firstElementChild;
public ?Dom\Element $lastElementChild;
public int $childElementCount;
function appendXml($data): bool;
function append(Dom\Node|string ...$nodes): void;
function prepend(Dom\Node|string ...$nodes): void;
function replaceChildren(Dom\Node|string ...$nodes): void;
function querySelector($selectors): ?Dom\Element;
function querySelectorAll($selectors): Dom\NodeList;
}
class DocumentType extends \Dom\Node implements \Dom\ChildNode {
public string $name;
public Dom\DtdNamedNodeMap $entities;
public Dom\DtdNamedNodeMap $notations;
public string $publicId;
public string $systemId;
public ?string $internalSubset;
function remove(): void;
function before(Dom\Node|string ...$nodes): void;
function after(Dom\Node|string ...$nodes): void;
function replaceWith(Dom\Node|string ...$nodes): void;
}
class DtdNamedNodeMap implements \Countable, \IteratorAggregate {
public int $length;
function item($index): Dom\Entity|Dom\Notation|null;
function getNamedItem($qualifiedName): Dom\Entity|Dom\Notation|null;
function getNamedItemNS($namespace, $localName): Dom\Entity|Dom\Notation|null;
function count(): int;
function getIterator(): Iterator;
}
class Element extends \Dom\Node implements \Dom\ChildNode, \Dom\ParentNode {
public ?string $namespaceURI;
public ?string $prefix;
public string $localName;
public string $tagName;
public string $id;
public string $className;
public Dom\TokenList $classList;
public Dom\NamedNodeMap $attributes;
public ?Dom\Element $firstElementChild;
public ?Dom\Element $lastElementChild;
public int $childElementCount;
public ?Dom\Element $previousElementSibling;
public ?Dom\Element $nextElementSibling;
public string $innerHTML;
public string $substitutedNodeValue;
function hasAttributes(): bool;
function getAttributeNames(): array;
function getAttribute($qualifiedName): ?string;
function getAttributeNS($namespace, $localName): ?string;
function setAttribute($qualifiedName, $value): void;
function setAttributeNS($namespace, $qualifiedName, $value): void;
function removeAttribute($qualifiedName): void;
function removeAttributeNS($namespace, $localName): void;
function toggleAttribute($qualifiedName, $force): bool;
function hasAttribute($qualifiedName): bool;
function hasAttributeNS($namespace, $localName): bool;
function getAttributeNode($qualifiedName): ?Dom\Attr;
function getAttributeNodeNS($namespace, $localName): ?Dom\Attr;
function setAttributeNode(Dom\Attr $attr): ?Dom\Attr;
function setAttributeNodeNS(Dom\Attr $attr): ?Dom\Attr;
function removeAttributeNode(Dom\Attr $attr): Dom\Attr;
function getElementsByTagName($qualifiedName): Dom\HTMLCollection;
function getElementsByTagNameNS($namespace, $localName): Dom\HTMLCollection;
function insertAdjacentElement(Dom\AdjacentPosition $where, Dom\Element $element): ?Dom\Element;
function insertAdjacentText(Dom\AdjacentPosition $where, $data): void;
function setIdAttribute($qualifiedName, $isId): void;
function setIdAttributeNS($namespace, $qualifiedName, $isId): void;
function setIdAttributeNode(Dom\Attr $attr, $isId): void;
function remove(): void;
function before(Dom\Node|string ...$nodes): void;
function after(Dom\Node|string ...$nodes): void;
function replaceWith(Dom\Node|string ...$nodes): void;
function append(Dom\Node|string ...$nodes): void;
function prepend(Dom\Node|string ...$nodes): void;
function replaceChildren(Dom\Node|string ...$nodes): void;
function querySelector($selectors): ?Dom\Element;
function querySelectorAll($selectors): Dom\NodeList;
function closest($selectors): ?Dom\Element;
function matches($selectors): bool;
function getInScopeNamespaces(): array;
function getDescendantNamespaces(): array;
function rename($namespaceURI, $qualifiedName): void;
}
class Entity extends \Dom\Node {
public ?string $publicId;
public ?string $systemId;
public ?string $notationName;
}
class EntityReference extends \Dom\Node {

}
class HTMLCollection implements \Countable, \IteratorAggregate {
public int $length;
function item($index): ?Dom\Element;
function namedItem($key): ?Dom\Element;
function count(): int;
function getIterator(): Iterator;
}
class HTMLDocument extends \Dom\Document {
static function createEmpty($encoding): Dom\HTMLDocument;
static function createFromFile($path, $options, $overrideEncoding): Dom\HTMLDocument;
static function createFromString($source, $options, $overrideEncoding): Dom\HTMLDocument;
function saveXml(?Dom\Node $node, $options): string|false;
function saveXmlFile($filename, $options): int|false;
function saveHtml(?Dom\Node $node): string;
function saveHtmlFile($filename): int|false;
}
class HTMLElement extends \Dom\Element {

}
class Implementation {
function createDocumentType($qualifiedName, $publicId, $systemId): Dom\DocumentType;
function createDocument($namespace, $qualifiedName, ?Dom\DocumentType $doctype): Dom\XMLDocument;
function createHTMLDocument($title): Dom\HTMLDocument;
}
class NamedNodeMap implements \Countable, \IteratorAggregate {
public int $length;
function item($index): ?Dom\Attr;
function getNamedItem($qualifiedName): ?Dom\Attr;
function getNamedItemNS($namespace, $localName): ?Dom\Attr;
function count(): int;
function getIterator(): Iterator;
}
class NamespaceInfo {
public ?string $prefix;
public ?string $namespaceURI;
public Dom\Element $element;
}
class Node {
const DOCUMENT_POSITION_DISCONNECTED = 0;
const DOCUMENT_POSITION_PRECEDING = 0;
const DOCUMENT_POSITION_FOLLOWING = 0;
const DOCUMENT_POSITION_CONTAINS = 0;
const DOCUMENT_POSITION_CONTAINED_BY = 0;
const DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC = 0;
public int $nodeType;
public string $nodeName;
public string $baseURI;
public bool $isConnected;
public ?Dom\Document $ownerDocument;
public ?Dom\Node $parentNode;
public ?Dom\Element $parentElement;
public Dom\NodeList $childNodes;
public ?Dom\Node $firstChild;
public ?Dom\Node $lastChild;
public ?Dom\Node $previousSibling;
public ?Dom\Node $nextSibling;
public ?string $nodeValue;
public ?string $textContent;
function getRootNode(array $options): Dom\Node;
function hasChildNodes(): bool;
function normalize(): void;
function cloneNode($deep): Dom\Node;
function isEqualNode(?Dom\Node $otherNode): bool;
function isSameNode(?Dom\Node $otherNode): bool;
function compareDocumentPosition(Dom\Node $other): int;
function contains(?Dom\Node $other): bool;
function lookupPrefix($namespace): ?string;
function lookupNamespaceURI($prefix): ?string;
function isDefaultNamespace($namespace): bool;
function insertBefore(Dom\Node $node, ?Dom\Node $child): Dom\Node;
function appendChild(Dom\Node $node): Dom\Node;
function replaceChild(Dom\Node $node, Dom\Node $child): Dom\Node;
function removeChild(Dom\Node $child): Dom\Node;
function getLineNo(): int;
function getNodePath(): string;
function C14N($exclusive, $withComments, ?array $xpath, ?array $nsPrefixes): string|false;
function C14NFile($uri, $exclusive, $withComments, ?array $xpath, ?array $nsPrefixes): int|false;
function __sleep(): array;
function __wakeup(): void;
}
class NodeList implements \Countable, \IteratorAggregate {
public int $length;
function count(): int;
function getIterator(): Iterator;
function item($index): ?Dom\Node;
}
class Notation extends \Dom\Node {
public string $publicId;
public string $systemId;
}
interface ParentNode {
function append(Dom\Node|string ...$nodes): void;
function prepend(Dom\Node|string ...$nodes): void;
function replaceChildren(Dom\Node|string ...$nodes): void;
function querySelector($selectors): ?Dom\Element;
function querySelectorAll($selectors): Dom\NodeList;
}
class ProcessingInstruction extends \Dom\CharacterData {
public string $target;
}
class Text extends \Dom\CharacterData {
public string $wholeText;
function splitText($offset): Dom\Text;
}
class TokenList implements \Countable, \IteratorAggregate {
public int $length;
public string $value;
function item($index): ?string;
function contains($token): bool;
function add(...$tokens): void;
function remove(...$tokens): void;
function toggle($token, $force): bool;
function replace($token, $newToken): bool;
function supports($token): bool;
function count(): int;
function getIterator(): Iterator;
}
class XMLDocument extends \Dom\Document {
public string $xmlEncoding;
public bool $xmlStandalone;
public string $xmlVersion;
public bool $formatOutput;
static function createEmpty($version, $encoding): Dom\XMLDocument;
static function createFromFile($path, $options, $overrideEncoding): Dom\XMLDocument;
static function createFromString($source, $options, $overrideEncoding): Dom\XMLDocument;
function createEntityReference($name): Dom\EntityReference;
function validate(): bool;
function xinclude($options): int;
function saveXml(?Dom\Node $node, $options): string|false;
function saveXmlFile($filename, $options): int|false;
}
class XPath {
public Dom\Document $document;
public bool $registerNodeNamespaces;
function __construct(Dom\Document $document, $registerNodeNS);
function evaluate($expression, ?Dom\Node $contextNode, $registerNodeNS): Dom\NodeList|string|float|bool|null;
function query($expression, ?Dom\Node $contextNode, $registerNodeNS): Dom\NodeList;
function registerNamespace($prefix, $namespace): bool;
function registerPhpFunctions(array|string|null $restrict): void;
function registerPhpFunctionNS($namespaceURI, $name, callable $callable): void;
static function quote($str): string;
}
}
namespace FFI {
class CData {

}
class CType {
const TYPE_VOID = 0;
const TYPE_FLOAT = 0;
const TYPE_DOUBLE = 0;
const TYPE_LONGDOUBLE = 0;
const TYPE_UINT8 = 0;
const TYPE_SINT8 = 0;
const TYPE_UINT16 = 0;
const TYPE_SINT16 = 0;
const TYPE_UINT32 = 0;
const TYPE_SINT32 = 0;
const TYPE_UINT64 = 0;
const TYPE_SINT64 = 0;
const TYPE_ENUM = 0;
const TYPE_BOOL = 0;
const TYPE_CHAR = 0;
const TYPE_POINTER = 0;
const TYPE_FUNC = 0;
const TYPE_ARRAY = 0;
const TYPE_STRUCT = 0;
const ATTR_CONST = 0;
const ATTR_INCOMPLETE_TAG = 0;
const ATTR_VARIADIC = 0;
const ATTR_INCOMPLETE_ARRAY = 0;
const ATTR_VLA = 0;
const ATTR_UNION = 0;
const ATTR_PACKED = 0;
const ATTR_MS_STRUCT = 0;
const ATTR_GCC_STRUCT = 0;
const ABI_DEFAULT = 0;
const ABI_CDECL = 0;
const ABI_FASTCALL = 0;
const ABI_THISCALL = 0;
const ABI_STDCALL = 0;
const ABI_PASCAL = 0;
const ABI_REGISTER = 0;
const ABI_MS = 0;
const ABI_SYSV = 0;
const ABI_VECTORCALL = 0;
function getName(): string;
function getKind(): int;
function getSize(): int;
function getAlignment(): int;
function getAttributes(): int;
function getEnumKind(): int;
function getArrayElementType(): FFI\CType;
function getArrayLength(): int;
function getPointerType(): FFI\CType;
function getStructFieldNames(): array;
function getStructFieldOffset($name): int;
function getStructFieldType($name): FFI\CType;
function getFuncABI(): int;
function getFuncReturnType(): FFI\CType;
function getFuncParameterCount(): int;
function getFuncParameterType($index): FFI\CType;
}
class Exception extends \Error {

}
class ParserException extends \FFI\Exception {

}
}
namespace FTP {
class Connection {

}
}
namespace Pcntl {
enum QosClass {
case UserInteractive;
case UserInitiated;
case Default;
case Utility;
case Background;
public string $name;
static function cases(): array;
}
}
namespace Pdo {
class Sqlite extends \PDO {
const DETERMINISTIC = 0;
const OPEN_READONLY = 0;
const OPEN_READWRITE = 0;
const OPEN_CREATE = 0;
const ATTR_OPEN_FLAGS = 0;
const ATTR_READONLY_STATEMENT = 0;
const ATTR_EXTENDED_RESULT_CODES = 0;
function createAggregate($name, callable $step, callable $finalize, $numArgs): bool;
function createCollation($name, callable $callback): bool;
function createFunction($function_name, callable $callback, $num_args, $flags): bool;
function loadExtension($name): void;
function openBlob($table, $column, $rowid, $dbname, $flags);
}
}
namespace Random {
class BrokenRandomEngineError extends \Random\RandomError {

}
interface CryptoSafeEngine extends \Random\Engine {

}
interface Engine {
function generate(): string;
}
enum IntervalBoundary {
case ClosedOpen;
case ClosedClosed;
case OpenClosed;
case OpenOpen;
public string $name;
static function cases(): array;
}
class RandomError extends \Error {

}
class RandomException extends \Exception {

}
class Randomizer {
public Random\Engine $engine;
function __construct(?Random\Engine $engine);
function nextInt(): int;
function nextFloat(): float;
function getFloat($min, $max, Random\IntervalBoundary $boundary): float;
function getInt($min, $max): int;
function getBytes($length): string;
function getBytesFromString($string, $length): string;
function shuffleArray(array $array): array;
function shuffleBytes($bytes): string;
function pickArrayKeys(array $array, $num): array;
function __serialize(): array;
function __unserialize(array $data): void;
}
}
namespace Random\Engine {
class Mt19937 implements \Random\Engine {
function __construct($seed, $mode);
function generate(): string;
function __serialize(): array;
function __unserialize(array $data): void;
function __debugInfo(): array;
}
class PcgOneseq128XslRr64 implements \Random\Engine {
function __construct($seed);
function generate(): string;
function jump($advance): void;
function __serialize(): array;
function __unserialize(array $data): void;
function __debugInfo(): array;
}
class Secure implements \Random\CryptoSafeEngine {
function generate(): string;
}
class Xoshiro256StarStar implements \Random\Engine {
function __construct($seed);
function generate(): string;
function jump(): void;
function jumpLong(): void;
function __serialize(): array;
function __unserialize(array $data): void;
function __debugInfo(): array;
}
}
