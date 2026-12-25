import module java.base;

enum ChronoField {
    NANO_OF_SECOND("NanoOfSecond"), NANO_OF_DAY("NanoOfDay"), MICRO_OF_SECOND("MicroOfSecond"), MICRO_OF_DAY("MicroOfDay"),
    MILLI_OF_SECOND("MilliOfSecond"), MILLI_OF_DAY("MilliOfDay"), SECOND_OF_MINUTE("SecondOfMinute"), SECOND_OF_DAY("SecondOfDay"),
    MINUTE_OF_HOUR("MinuteOfHour"), MINUTE_OF_DAY("MinuteOfDay"), HOUR_OF_AMPM("HourOfAmPm"),
    CLOCK_HOUR_OF_AMPM("ClockHourOfAmPm"), HOUR_OF_DAY("HourOfDay"), CLOCK_HOUR_OF_DAY("ClockHourOfDay"),
    AMPM_OF_DAY("AmPmOfDay"), DAY_OF_WEEK("DayOfWeek"), ALIGNED_DAY_OF_WEEK_IN_MONTH("AlignedDayOfWeekInMonth"),
    ALIGNED_DAY_OF_WEEK_IN_YEAR("AlignedDayOfWeekInYear"), DAY_OF_MONTH("DayOfMonth"), DAY_OF_YEAR("DayOfYear"),
    EPOCH_DAY("EpochDay"), ALIGNED_WEEK_OF_MONTH("AlignedWeekOfMonth"), ALIGNED_WEEK_OF_YEAR("AlignedWeekOfYear"),
    MONTH_OF_YEAR("MonthOfYear"), PROLEPTIC_MONTH("ProlepticMonth"), YEAR_OF_ERA("YearOfEra"), YEAR("Year"), ERA("Era"),
    INSTANT_SECONDS("InstantSeconds"), OFFSET_SECONDS("OffsetSeconds");

    private final String label;

    ChronoField(String label) { this.label = label; }

    public boolean isTimeBased() { return ordinal() < DAY_OF_WEEK.ordinal(); }
    public boolean isDateBased() { return ordinal() >= DAY_OF_WEEK.ordinal() && ordinal() <= ERA.ordinal(); }
    public String toString() { return label; }
}
