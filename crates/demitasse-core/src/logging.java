import module java.base;

class Level {
    public static final Level OFF = new Level("OFF", Integer.MAX_VALUE);
    public static final Level SEVERE = new Level("SEVERE", 1000);
    public static final Level WARNING = new Level("WARNING", 900);
    public static final Level INFO = new Level("INFO", 800);
    public static final Level CONFIG = new Level("CONFIG", 700);
    public static final Level FINE = new Level("FINE", 500);
    public static final Level FINER = new Level("FINER", 400);
    public static final Level FINEST = new Level("FINEST", 300);
    public static final Level ALL = new Level("ALL", Integer.MIN_VALUE);

    private static final Map<String, String> JAPANESE_NAMES = Map.of(
        "SEVERE", "重大", "WARNING", "警告", "INFO", "情報", "CONFIG", "構成", "FINE", "普通", "FINER", "詳細", "FINEST", "最も詳細");

    private final String name;
    private final int value;

    private Level(String name, int value) { this.name = name; this.value = value; }

    public String getName() { return name; }
    public String getLocalizedName() {
        boolean isJapanese = Locale.getDefault().getLanguage().equals("ja");
        return isJapanese ? JAPANESE_NAMES.getOrDefault(name, name) : name;
    }
    public int intValue() { return value; }
    public String toString() { return name; }
}

class LogRecord {
    private final Level level;
    private String message;
    private Throwable thrown;
    private String loggerName;

    LogRecord(Level level, String message) { this.level = level; this.message = message; }

    public Level getLevel() { return level; }
    public String getMessage() { return message; }
    public void setMessage(String message) { this.message = message; }
    public Throwable getThrown() { return thrown; }
    public void setThrown(Throwable thrown) { this.thrown = thrown; }
    public String getLoggerName() { return loggerName; }
    public void setLoggerName(String name) { loggerName = name; }
}

abstract class Handler {
    private Level level = Level.ALL;

    public abstract void publish(LogRecord record);
    public abstract void flush();
    public abstract void close();

    public Level getLevel() { return level; }
    public void setLevel(Level level) { this.level = level; }
    public boolean isLoggable(LogRecord record) {
        return level != Level.OFF && record.getLevel().intValue() >= level.intValue();
    }
}

class ConsoleHandler extends Handler {
    ConsoleHandler() { setLevel(Level.INFO); }

    public void publish(LogRecord record) {
        if (!isLoggable(record)) return;
        System.err.println(record.getLevel().getLocalizedName() + ": " + record.getMessage());
        if (record.getThrown() != null) System.err.println(record.getThrown());
    }
    public void flush() {}
    public void close() {}
}

class Logger {
    private static final Map<String, Logger> LOGGERS = new HashMap<>();
    private static Logger root;

    private final String name;
    private final List<Handler> handlers = new ArrayList<>();
    private Level level;
    private boolean useParentHandlers = true;

    private Logger(String name) { this.name = name; }

    public static Logger getLogger(String name) {
        if (root == null) {
            root = new Logger("");
            root.level = Level.INFO;
            root.handlers.add(new ConsoleHandler());
        }
        if (name.isEmpty()) return root;
        Logger logger = LOGGERS.get(name);
        if (logger == null) {
            logger = new Logger(name);
            LOGGERS.put(name, logger);
        }
        return logger;
    }

    public String getName() { return name; }
    public Level getLevel() { return level; }
    public void setLevel(Level level) { this.level = level; }
    public Handler[] getHandlers() {
        Handler[] copy = new Handler[handlers.size()];
        for (int i = 0; i < copy.length; i++) copy[i] = handlers.get(i);
        return copy;
    }
    public void addHandler(Handler handler) { handlers.add(handler); }
    public void removeHandler(Handler handler) { handlers.remove(handler); }
    public void setUseParentHandlers(boolean use) { useParentHandlers = use; }

    public boolean isLoggable(Level target) {
        Level limit = level == null ? root.level : level;
        return limit != Level.OFF && target.intValue() >= limit.intValue();
    }

    private void send(Level level, String message, Throwable thrown) {
        if (!isLoggable(level)) return;
        LogRecord record = new LogRecord(level, message);
        record.setThrown(thrown);
        record.setLoggerName(name);
        for (Handler handler : handlers) handler.publish(record);
        if (this != root && useParentHandlers) {
            for (Handler handler : root.handlers) handler.publish(record);
        }
    }

    public void log(Level level, String message) { send(level, message, null); }
    public void log(Level level, String message, Throwable thrown) { send(level, message, thrown); }
    public void severe(String message) { send(Level.SEVERE, message, null); }
    public void warning(String message) { send(Level.WARNING, message, null); }
    public void info(String message) { send(Level.INFO, message, null); }
    public void config(String message) { send(Level.CONFIG, message, null); }
    public void fine(String message) { send(Level.FINE, message, null); }
    public void finer(String message) { send(Level.FINER, message, null); }
    public void finest(String message) { send(Level.FINEST, message, null); }
}
