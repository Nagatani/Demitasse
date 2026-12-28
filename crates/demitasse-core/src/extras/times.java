import module java.base;

final class __ExtraLocalTime {
    static LocalTime ofSecondOfDay(long second) {
        if (second < 0 || second >= 86400) {
            throw new DateTimeException("Invalid value for SecondOfDay (valid values 0 - 86399): " + second);
        }
        return LocalTime.of((int) (second / 3600), (int) (second / 60 % 60), (int) (second % 60));
    }

    static LocalTime ofNanoOfDay(long nano) {
        if (nano < 0 || nano >= 86400_000_000_000L) {
            throw new DateTimeException("Invalid value for NanoOfDay (valid values 0 - 86399999999999): " + nano);
        }
        return ofSecondOfDay(nano / 1_000_000_000).withNano((int) (nano % 1_000_000_000));
    }

    static long toNanoOfDay(LocalTime self) { return self.toSecondOfDay() * 1_000_000_000L + self.getNano(); }
    static LocalDateTime atDate(LocalTime self, LocalDate date) { return LocalDateTime.of(date, self); }
}

final class __ExtraLocalDateTime {
    static long toEpochSecond(LocalDateTime self, ZoneOffset offset) { return self.atZone(offset).toEpochSecond(); }
    static Instant toInstant(LocalDateTime self, ZoneOffset offset) { return self.atZone(offset).toInstant(); }
}

final class __ExtraDuration {
    static boolean isPositive(Duration self) { return !self.isNegative() && !self.isZero(); }
}

final class __ExtraPeriod {
    static Period withDays(Period self, int days) { return Period.of(self.getYears(), self.getMonths(), days); }
    static Period withMonths(Period self, int months) { return Period.of(self.getYears(), months, self.getDays()); }
    static Period withYears(Period self, int years) { return Period.of(years, self.getMonths(), self.getDays()); }
}

final class __ExtraZonedDateTime {
    static ZonedDateTime ofInstant(Instant instant, ZoneId zone) { return instant.atZone(zone); }
}
