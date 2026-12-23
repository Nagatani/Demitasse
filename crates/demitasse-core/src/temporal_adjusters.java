import module java.base;

interface TemporalAdjuster {
    LocalDate adjustInto(LocalDate date);
}

final class TemporalAdjusters {
    private TemporalAdjusters() {}

    private static int distance(LocalDate from, DayOfWeek to) {
        return Math.floorMod(to.getValue() - from.getDayOfWeek().getValue(), 7);
    }

    static TemporalAdjuster firstDayOfMonth() { return d -> d.withDayOfMonth(1); }
    static TemporalAdjuster lastDayOfMonth() { return d -> d.withDayOfMonth(d.lengthOfMonth()); }
    static TemporalAdjuster firstDayOfNextMonth() { return d -> d.withDayOfMonth(1).plusMonths(1); }
    static TemporalAdjuster firstDayOfYear() { return d -> LocalDate.of(d.getYear(), 1, 1); }
    static TemporalAdjuster lastDayOfYear() { return d -> LocalDate.of(d.getYear(), 12, 31); }
    static TemporalAdjuster firstDayOfNextYear() { return d -> LocalDate.of(d.getYear() + 1, 1, 1); }

    static TemporalAdjuster nextOrSame(DayOfWeek day) { return d -> d.plusDays(distance(d, day)); }
    static TemporalAdjuster next(DayOfWeek day) { return d -> d.plusDays(1).plusDays(distance(d.plusDays(1), day)); }
    static TemporalAdjuster previousOrSame(DayOfWeek day) {
        return d -> d.minusDays(Math.floorMod(-distance(d, day), 7));
    }
    static TemporalAdjuster previous(DayOfWeek day) {
        return d -> d.minusDays(1).minusDays(Math.floorMod(-distance(d.minusDays(1), day), 7));
    }
    static TemporalAdjuster firstInMonth(DayOfWeek day) {
        return d -> d.withDayOfMonth(1).plusDays(distance(d.withDayOfMonth(1), day));
    }
    static TemporalAdjuster lastInMonth(DayOfWeek day) {
        return d -> {
            LocalDate last = d.withDayOfMonth(d.lengthOfMonth());
            return last.minusDays(Math.floorMod(-distance(last, day), 7));
        };
    }
}
