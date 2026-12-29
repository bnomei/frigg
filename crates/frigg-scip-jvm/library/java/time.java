package java.time;

import java.io.Serializable;
import java.time.chrono.*;
import java.time.format.DateTimeFormatter;
import java.time.temporal.*;
import java.util.Map;

class Instant implements Temporal, TemporalAdjuster, Comparable<Instant>, Serializable {
    static Instant EPOCH, MIN, MAX;
    static Instant now();
    static Instant now(Clock clock);
    static Instant ofEpochSecond(long seconds);
    static Instant ofEpochSecond(long seconds, long nanos);
    static Instant ofEpochMilli(long millis);
    static Instant parse(CharSequence text);
    static Instant from(TemporalAccessor value);
    long getEpochSecond();
    int getNano();
    long toEpochMilli();
    Instant plus(TemporalAmount amount);
    Instant plus(long count, TemporalUnit unit);
    Instant plusSeconds(long count);
    Instant plusMillis(long count);
    Instant plusNanos(long count);
    Instant minus(TemporalAmount amount);
    Instant minus(long count, TemporalUnit unit);
    Instant minusSeconds(long count);
    Instant minusMillis(long count);
    Instant truncatedTo(TemporalUnit unit);
    boolean isAfter(Instant other);
    boolean isBefore(Instant other);
    ZonedDateTime atZone(ZoneId zone);
    OffsetDateTime atOffset(ZoneOffset offset);
    int compareTo(Instant other);
}
class Duration implements TemporalAmount, Comparable<Duration>, Serializable {
    static Duration ZERO;
    static Duration ofDays(long count);
    static Duration ofHours(long count);
    static Duration ofMinutes(long count);
    static Duration ofSeconds(long count);
    static Duration ofSeconds(long count, long nanos);
    static Duration ofMillis(long count);
    static Duration ofNanos(long count);
    static Duration of(long count, TemporalUnit unit);
    static Duration between(Temporal start, Temporal end);
    static Duration parse(CharSequence text);
    long getSeconds();
    int getNano();
    boolean isZero();
    boolean isNegative();
    boolean isPositive();
    Duration plus(Duration other);
    Duration plus(long a, TemporalUnit b);
    Duration plusSeconds(long count);
    Duration plusMillis(long count);
    Duration plusNanos(long count);
    Duration minus(Duration other);
    Duration minus(long a, TemporalUnit b);
    Duration minusMillis(long count);
    Duration multipliedBy(long count);
    Duration dividedBy(long count);
    long dividedBy(Duration other);
    Duration negated();
    Duration abs();
    long toDays();
    long toHours();
    long toMinutes();
    long toSeconds();
    long toMillis();
    long toNanos();
    int toHoursPart();
    int toMinutesPart();
    int toSecondsPart();
    int toMillisPart();
    int compareTo(Duration other);
}
class Period implements ChronoPeriod, Serializable { static Period ZERO; static Period of(int years, int months, int days); static Period ofDays(int count); static Period ofWeeks(int count); static Period ofMonths(int count); static Period ofYears(int count); static Period between(LocalDate start, LocalDate end); static Period parse(CharSequence text); int getDays(); int getMonths(); int getYears(); long toTotalMonths(); boolean isNegative(); boolean isZero(); }
class LocalDate implements Temporal, TemporalAdjuster, ChronoLocalDate, Serializable {
    static LocalDate MIN, MAX, EPOCH;
    static LocalDate now();
    static LocalDate now(ZoneId zone);
    static LocalDate now(Clock clock);
    static LocalDate of(int year, int month, int day);
    static LocalDate of(int year, Month month, int day);
    static LocalDate ofEpochDay(long day);
    static LocalDate ofYearDay(int year, int day);
    static LocalDate parse(CharSequence text);
    static LocalDate parse(CharSequence text, DateTimeFormatter format);
    static LocalDate from(TemporalAccessor value);
    int getYear();
    int getMonthValue();
    Month getMonth();
    int getDayOfMonth();
    int getDayOfYear();
    DayOfWeek getDayOfWeek();
    boolean isLeapYear();
    int lengthOfMonth();
    int lengthOfYear();
    LocalDate withYear(int year);
    LocalDate withMonth(int month);
    LocalDate withDayOfMonth(int day);
    LocalDate with(TemporalAdjuster adjuster);
    LocalDate with(TemporalField a, long b);
    LocalDate plus(TemporalAmount amount);
    LocalDate plus(long count, TemporalUnit unit);
    LocalDate plusDays(long count);
    LocalDate plusWeeks(long count);
    LocalDate plusMonths(long count);
    LocalDate plusYears(long count);
    LocalDate minus(TemporalAmount amount);
    LocalDate minus(long count, TemporalUnit unit);
    LocalDate minusDays(long count);
    LocalDate minusWeeks(long count);
    LocalDate minusMonths(long count);
    LocalDate minusYears(long count);
    LocalDateTime atStartOfDay();
    ZonedDateTime atStartOfDay(ZoneId zone);
    LocalDateTime atTime(LocalTime time);
    LocalDateTime atTime(int hour, int minute);
    OffsetDateTime atTime(OffsetTime a);
    LocalDateTime atTime(int a, int b, int c);
    LocalDateTime atTime(int a, int b, int c, int d);
    String format(DateTimeFormatter format);
    long toEpochDay();
    Period until(ChronoLocalDate end);
    long until(Temporal a, TemporalUnit b);
}
class LocalTime implements Temporal, TemporalAdjuster, Comparable<LocalTime>, Serializable {
    static LocalTime MIN, MAX, MIDNIGHT, NOON;
    static LocalTime now();
    static LocalTime now(Clock a);
    static LocalTime now(ZoneId a);
    static LocalTime of(int hour, int minute);
    static LocalTime of(int hour, int minute, int second);
    static LocalTime of(int hour, int minute, int second, int nano);
    static LocalTime parse(CharSequence text);
    static LocalTime parse(CharSequence text, DateTimeFormatter format);
    int getHour();
    int getMinute();
    int getSecond();
    int getNano();
    LocalTime plusHours(long count);
    LocalTime plusMinutes(long count);
    LocalTime plusSeconds(long count);
    LocalTime minusHours(long count);
    LocalTime minusMinutes(long count);
    LocalTime truncatedTo(TemporalUnit unit);
    LocalTime withNano(int nano);
    boolean isAfter(LocalTime other);
    boolean isBefore(LocalTime other);
    String format(DateTimeFormatter format);
    int toSecondOfDay();
    int compareTo(LocalTime other);
}
class LocalDateTime implements Temporal, TemporalAdjuster, ChronoLocalDateTime<LocalDate>, Serializable {
    static LocalDateTime MIN, MAX;
    static LocalDateTime now();
    static LocalDateTime now(ZoneId zone);
    static LocalDateTime now(Clock clock);
    static LocalDateTime of(int year, int month, int day, int hour, int minute);
    static LocalDateTime of(int year, int month, int day, int hour, int minute, int second);
    static LocalDateTime of(int year, int month, int day, int hour, int minute, int second, int nano);
    static LocalDateTime of(int year, Month month, int day, int hour, int minute);
    static LocalDateTime of(LocalDate date, LocalTime time);
    static LocalDateTime of(int a, Month b, int c, int d, int e, int f);
    static LocalDateTime of(int a, Month b, int c, int d, int e, int f, int g);
    static LocalDateTime ofInstant(Instant instant, ZoneId zone);
    static LocalDateTime ofEpochSecond(long seconds, int nanos, ZoneOffset offset);
    static LocalDateTime parse(CharSequence text);
    static LocalDateTime parse(CharSequence text, DateTimeFormatter format);
    int getYear();
    int getMonthValue();
    Month getMonth();
    int getDayOfMonth();
    DayOfWeek getDayOfWeek();
    int getHour();
    int getMinute();
    int getSecond();
    int getNano();
    LocalDateTime plus(TemporalAmount amount);
    LocalDateTime plus(long count, TemporalUnit unit);
    LocalDateTime plusDays(long count);
    LocalDateTime plusWeeks(long count);
    LocalDateTime plusMonths(long count);
    LocalDateTime plusYears(long count);
    LocalDateTime plusHours(long count);
    LocalDateTime plusMinutes(long count);
    LocalDateTime plusSeconds(long count);
    LocalDateTime plusNanos(long count);
    LocalDateTime minus(TemporalAmount amount);
    LocalDateTime minus(long count, TemporalUnit unit);
    LocalDateTime minusDays(long count);
    LocalDateTime minusHours(long count);
    LocalDateTime minusMinutes(long count);
    LocalDateTime minusSeconds(long count);
    LocalDateTime truncatedTo(TemporalUnit unit);
    LocalDateTime withNano(int nano);
    LocalDate toLocalDate();
    LocalTime toLocalTime();
    ZonedDateTime atZone(ZoneId zone);
    OffsetDateTime atOffset(ZoneOffset offset);
    String format(DateTimeFormatter format);
}
class ZonedDateTime implements Temporal, ChronoZonedDateTime<LocalDate>, Serializable {
    static ZonedDateTime now();
    static ZonedDateTime now(ZoneId zone);
    static ZonedDateTime now(Clock clock);
    static ZonedDateTime of(LocalDateTime time, ZoneId zone);
    static ZonedDateTime of(LocalDate date, LocalTime time, ZoneId zone);
    static ZonedDateTime of(int year, int month, int day, int hour, int minute, int second, int nano, ZoneId zone);
    static ZonedDateTime ofInstant(Instant instant, ZoneId zone);
    static ZonedDateTime ofInstant(LocalDateTime a, ZoneOffset b, ZoneId c);
    static ZonedDateTime parse(CharSequence text);
    static ZonedDateTime parse(CharSequence text, DateTimeFormatter format);
    ZonedDateTime plusDays(long count);
    ZonedDateTime plusHours(long count);
    ZonedDateTime minusDays(long count);
    ZonedDateTime withZoneSameInstant(ZoneId zone);
    ZonedDateTime truncatedTo(TemporalUnit unit);
    LocalDateTime toLocalDateTime();
    LocalDate toLocalDate();
    LocalTime toLocalTime();
    OffsetDateTime toOffsetDateTime();
    Instant toInstant();
    ZoneId getZone();
    ZoneOffset getOffset();
    int getYear();
    int getMonthValue();
    int getDayOfMonth();
    int getHour();
    int getMinute();
    String format(DateTimeFormatter format);
}
class OffsetDateTime implements Temporal, TemporalAdjuster, Comparable<OffsetDateTime>, Serializable { static OffsetDateTime now(); static OffsetDateTime now(ZoneId zone); static OffsetDateTime now(Clock a); static OffsetDateTime of(LocalDateTime time, ZoneOffset offset); static OffsetDateTime of(int year, int month, int day, int hour, int minute, int second, int nano, ZoneOffset offset); static OffsetDateTime of(LocalDate a, LocalTime b, ZoneOffset c); static OffsetDateTime ofInstant(Instant instant, ZoneId zone); static OffsetDateTime parse(CharSequence text); static OffsetDateTime parse(CharSequence text, DateTimeFormatter format); Instant toInstant(); LocalDateTime toLocalDateTime(); LocalDate toLocalDate(); ZonedDateTime toZonedDateTime(); ZoneOffset getOffset(); OffsetDateTime plusDays(long count); OffsetDateTime minusDays(long count); String format(DateTimeFormatter format); int compareTo(OffsetDateTime other); }
class OffsetTime implements Temporal, Comparable<OffsetTime>, Serializable, TemporalAdjuster { static OffsetTime now(); static OffsetTime now(Clock a); static OffsetTime now(ZoneId a); static OffsetTime of(LocalTime time, ZoneOffset offset); static OffsetTime of(int a, int b, int c, int d, ZoneOffset e); int compareTo(OffsetTime other); }
class Year implements Temporal, Comparable<Year>, Serializable, TemporalAdjuster { static Year now(); static Year now(Clock a); static Year now(ZoneId a); static Year of(int year); int getValue(); boolean isLeap(); static boolean isLeap(long a); int compareTo(Year other); }
class YearMonth implements Temporal, Comparable<YearMonth>, Serializable, TemporalAdjuster { static YearMonth now(); static YearMonth now(Clock a); static YearMonth now(ZoneId a); static YearMonth of(int year, int month); static YearMonth of(int year, Month month); static YearMonth parse(CharSequence text); static YearMonth parse(CharSequence a, DateTimeFormatter b); int getYear(); Month getMonth(); int getMonthValue(); LocalDate atDay(int day); LocalDate atEndOfMonth(); int lengthOfMonth(); YearMonth plusMonths(long count); YearMonth minusMonths(long count); int compareTo(YearMonth other); }
class MonthDay implements TemporalAccessor, Comparable<MonthDay>, Serializable, TemporalAdjuster { static MonthDay of(int month, int day); static MonthDay of(Month a, int b); int compareTo(MonthDay other); }
enum Month implements TemporalAccessor, TemporalAdjuster { JANUARY, FEBRUARY, MARCH, APRIL, MAY, JUNE, JULY, AUGUST, SEPTEMBER, OCTOBER, NOVEMBER, DECEMBER; static Month of(int month); int getValue(); Month plus(long count); Month minus(long count); String getDisplayName(java.time.format.TextStyle style, java.util.Locale locale); }
enum DayOfWeek implements TemporalAccessor, TemporalAdjuster { MONDAY, TUESDAY, WEDNESDAY, THURSDAY, FRIDAY, SATURDAY, SUNDAY; static DayOfWeek of(int day); int getValue(); DayOfWeek plus(long count); DayOfWeek minus(long count); String getDisplayName(java.time.format.TextStyle style, java.util.Locale locale); }
abstract class ZoneId implements Serializable { static ZoneId systemDefault(); static ZoneId of(String id); static ZoneId of(String a, Map<String, String> b); static java.util.Set<String> getAvailableZoneIds(); String getId(); java.time.zone.ZoneRules getRules(); }
class ZoneOffset extends ZoneId implements TemporalAccessor, Comparable<ZoneOffset>, TemporalAdjuster, Serializable { static ZoneOffset UTC, MIN, MAX; static ZoneOffset of(String id); static ZoneOffset ofHours(int count); static ZoneOffset ofHoursMinutes(int hours, int minutes); static ZoneOffset ofTotalSeconds(int count); int getTotalSeconds(); int compareTo(ZoneOffset other); }
abstract class Clock { Clock() {} static Clock systemUTC(); static Clock systemDefaultZone(); static Clock system(ZoneId zone); static Clock fixed(Instant instant, ZoneId zone); static Clock offset(Clock clock, Duration duration); static Clock tick(Clock clock, Duration duration); ZoneId getZone(); Clock withZone(ZoneId zone); long millis(); Instant instant(); }
class DateTimeException extends RuntimeException { DateTimeException(String message) {} DateTimeException(String message, Throwable cause) {} }
