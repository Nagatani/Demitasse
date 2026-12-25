import module java.base;

class TimeZone {
    private final ZoneId zone;

    private TimeZone(ZoneId zone) { this.zone = zone; }

    static TimeZone getDefault() { return new TimeZone(ZoneId.systemDefault()); }

    static TimeZone getTimeZone(ZoneId zone) {
        String id = zone.getId();
        return new TimeZone(id.startsWith("+") || id.startsWith("-") ? ZoneId.of("GMT" + id) : id.equals("Z") ? ZoneId.of("UTC") : zone);
    }

    static TimeZone getTimeZone(String id) {
        boolean isOffset = id.equals("Z") || id.startsWith("+") || id.startsWith("-");
        if (isOffset || id.length() > 3 && id.startsWith("UTC")) return new TimeZone(ZoneId.of("GMT"));
        // `GMT-3:30` のように、時が1桁のもの
        boolean isShort = id.startsWith("GMT") && id.length() == 8 && id.charAt(5) == ':';
        return new TimeZone(ZoneId.of(isShort ? id.substring(0, 4) + "0" + id.substring(4) : id));
    }

    String getID() { return zone.getId(); }
    ZoneId toZoneId() { return zone; }

    /** 夏時間でないときの時差（ミリ秒） */
    int getRawOffset() {
        int january = LocalDateTime.of(2026, 1, 1, 0, 0).atZone(zone).getOffset().getTotalSeconds();
        int july = LocalDateTime.of(2026, 7, 1, 0, 0).atZone(zone).getOffset().getTotalSeconds();
        return Math.min(january, july) * 1000;
    }

    int getOffset(long millis) { return Instant.ofEpochMilli(millis).atZone(zone).getOffset().getTotalSeconds() * 1000; }

    boolean hasSameRules(TimeZone other) { return other != null && zone.equals(other.zone); }

    @Override public boolean equals(Object other) { return other instanceof TimeZone t && zone.equals(t.zone); }
    @Override public int hashCode() { return zone.hashCode(); }
}
