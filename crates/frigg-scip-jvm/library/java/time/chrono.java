package java.time.chrono;

import java.time.temporal.*;

interface ChronoLocalDate extends Temporal, TemporalAdjuster, Comparable<ChronoLocalDate> { default boolean isAfter(ChronoLocalDate other) {} default boolean isBefore(ChronoLocalDate other) {} default boolean isEqual(ChronoLocalDate other) {} default int compareTo(ChronoLocalDate other) {} }
interface ChronoLocalDateTime<D extends ChronoLocalDate> extends Temporal, TemporalAdjuster, Comparable<ChronoLocalDateTime<?>> { default boolean isAfter(ChronoLocalDateTime<?> other) {} default boolean isBefore(ChronoLocalDateTime<?> other) {} default boolean isEqual(ChronoLocalDateTime<?> other) {} default int compareTo(ChronoLocalDateTime<?> other) {} default java.time.Instant toInstant(java.time.ZoneOffset offset) {} default long toEpochSecond(java.time.ZoneOffset offset) {} }
interface ChronoZonedDateTime<D extends ChronoLocalDate> extends Temporal, Comparable<ChronoZonedDateTime<?>> { default boolean isAfter(ChronoZonedDateTime<?> other) {} default boolean isBefore(ChronoZonedDateTime<?> other) {} default int compareTo(ChronoZonedDateTime<?> other) {} default long toEpochSecond() {} }
interface ChronoPeriod extends TemporalAmount {}
