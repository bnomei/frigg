package java.time.format;

import java.text.ParsePosition;
import java.time.temporal.TemporalAccessor;
import java.time.temporal.TemporalQuery;

class DateTimeFormatter {
    static DateTimeFormatter ISO_LOCAL_DATE, ISO_DATE, ISO_LOCAL_TIME, ISO_TIME, ISO_LOCAL_DATE_TIME, ISO_DATE_TIME, ISO_OFFSET_DATE_TIME, ISO_ZONED_DATE_TIME, ISO_INSTANT, BASIC_ISO_DATE, RFC_1123_DATE_TIME;
    static DateTimeFormatter ofPattern(String pattern);
    static DateTimeFormatter ofPattern(String pattern, java.util.Locale locale);
    static DateTimeFormatter ofLocalizedDate(FormatStyle style);
    static DateTimeFormatter ofLocalizedTime(FormatStyle style);
    static DateTimeFormatter ofLocalizedDateTime(FormatStyle style);
    static DateTimeFormatter ofLocalizedDateTime(FormatStyle a, FormatStyle b);
    DateTimeFormatter withZone(java.time.ZoneId zone);
    DateTimeFormatter withLocale(java.util.Locale locale);
    String format(TemporalAccessor value);
    TemporalAccessor parse(CharSequence text);
    TemporalAccessor parse(CharSequence a, ParsePosition b);
    <T> T parse(CharSequence a, TemporalQuery<T> b);
}
class DateTimeFormatterBuilder { DateTimeFormatterBuilder() {} DateTimeFormatterBuilder append(DateTimeFormatter format); DateTimeFormatterBuilder appendPattern(String pattern); DateTimeFormatterBuilder appendLiteral(String text); DateTimeFormatterBuilder appendLiteral(char value); DateTimeFormatterBuilder parseCaseInsensitive(); DateTimeFormatter toFormatter(); DateTimeFormatter toFormatter(java.util.Locale locale); }
enum FormatStyle { FULL, LONG, MEDIUM, SHORT }
enum TextStyle { FULL, FULL_STANDALONE, SHORT, SHORT_STANDALONE, NARROW, NARROW_STANDALONE }
class DateTimeParseException extends java.time.DateTimeException { DateTimeParseException(String message, CharSequence text, int index) {} DateTimeParseException(String a, CharSequence b, int c, Throwable d) {} }
