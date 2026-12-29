package java.time.temporal;

interface TemporalAccessor { boolean isSupported(TemporalField field); default int get(TemporalField field) {} long getLong(TemporalField field); }
interface Temporal extends TemporalAccessor { long until(Temporal end, TemporalUnit unit); }
interface TemporalAdjuster { Temporal adjustInto(Temporal value); }
interface TemporalAmount { long get(TemporalUnit unit); java.util.List<TemporalUnit> getUnits(); }
interface TemporalField {}
interface TemporalUnit { java.time.Duration getDuration(); long between(Temporal start, Temporal end); }
enum ChronoUnit implements TemporalUnit { NANOS, MICROS, MILLIS, SECONDS, MINUTES, HOURS, HALF_DAYS, DAYS, WEEKS, MONTHS, YEARS, DECADES, CENTURIES, MILLENNIA, ERAS, FOREVER }
enum ChronoField implements TemporalField { NANO_OF_SECOND, MICRO_OF_SECOND, MILLI_OF_SECOND, SECOND_OF_MINUTE, MINUTE_OF_HOUR, HOUR_OF_DAY, DAY_OF_WEEK, DAY_OF_MONTH, DAY_OF_YEAR, EPOCH_DAY, MONTH_OF_YEAR, YEAR, INSTANT_SECONDS, OFFSET_SECONDS }
class TemporalAdjusters { static TemporalAdjuster firstDayOfMonth(); static TemporalAdjuster lastDayOfMonth(); static TemporalAdjuster firstDayOfNextMonth(); static TemporalAdjuster next(java.time.DayOfWeek day); static TemporalAdjuster nextOrSame(java.time.DayOfWeek day); static TemporalAdjuster previous(java.time.DayOfWeek day); static TemporalAdjuster previousOrSame(java.time.DayOfWeek day); }
class UnsupportedTemporalTypeException extends java.time.DateTimeException { UnsupportedTemporalTypeException(String message) {} UnsupportedTemporalTypeException(String a, Throwable b) {} }
