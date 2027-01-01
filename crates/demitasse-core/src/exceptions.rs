//! 組み込み例外クラスの継承関係。意味解析（検査例外の判定・catch の順序）と VM（catch の照合）で共有する。

pub struct BuiltinException {
    pub name: &'static str,
    /// 親クラス名（`Throwable` だけ空文字列）
    pub parent: &'static str,
    pub package: &'static str,
}

const fn ex(name: &'static str, parent: &'static str, package: &'static str) -> BuiltinException {
    BuiltinException { name, parent, package }
}

pub const BUILTIN_EXCEPTIONS: &[BuiltinException] = &[
    ex("Throwable", "", "java.lang"),
    ex("Exception", "Throwable", "java.lang"),
    ex("Error", "Throwable", "java.lang"),
    ex("AssertionError", "Error", "java.lang"),
    ex("IOError", "Error", "java.io"),
    ex("VirtualMachineError", "Error", "java.lang"),
    ex("StackOverflowError", "VirtualMachineError", "java.lang"),
    ex("OutOfMemoryError", "VirtualMachineError", "java.lang"),
    ex("RuntimeException", "Exception", "java.lang"),
    ex("InterruptedException", "Exception", "java.lang"),
    ex("CloneNotSupportedException", "Exception", "java.lang"),
    ex("IOException", "Exception", "java.io"),
    ex("FileNotFoundException", "IOException", "java.io"),
    ex("UnsupportedEncodingException", "IOException", "java.io"),
    ex("EOFException", "IOException", "java.io"),
    ex("FileSystemException", "IOException", "java.nio.file"),
    ex("NoSuchFileException", "FileSystemException", "java.nio.file"),
    ex("FileAlreadyExistsException", "FileSystemException", "java.nio.file"),
    ex("DirectoryNotEmptyException", "FileSystemException", "java.nio.file"),
    ex("NotDirectoryException", "FileSystemException", "java.nio.file"),
    ex("CharacterCodingException", "IOException", "java.nio.charset"),
    ex("MalformedInputException", "CharacterCodingException", "java.nio.charset"),
    ex("ArithmeticException", "RuntimeException", "java.lang"),
    ex("ArrayStoreException", "RuntimeException", "java.lang"),
    ex("ClassCastException", "RuntimeException", "java.lang"),
    ex("IllegalArgumentException", "RuntimeException", "java.lang"),
    ex("IllegalStateException", "RuntimeException", "java.lang"),
    ex("IllegalMonitorStateException", "RuntimeException", "java.lang"),
    ex("IndexOutOfBoundsException", "RuntimeException", "java.lang"),
    ex("NegativeArraySizeException", "RuntimeException", "java.lang"),
    ex("NullPointerException", "RuntimeException", "java.lang"),
    ex("SecurityException", "RuntimeException", "java.lang"),
    ex("UnsupportedOperationException", "RuntimeException", "java.lang"),
    ex("NumberFormatException", "IllegalArgumentException", "java.lang"),
    ex("ArrayIndexOutOfBoundsException", "IndexOutOfBoundsException", "java.lang"),
    ex("StringIndexOutOfBoundsException", "IndexOutOfBoundsException", "java.lang"),
    ex("NoSuchElementException", "RuntimeException", "java.util"),
    ex("ConcurrentModificationException", "RuntimeException", "java.util"),
    ex("EmptyStackException", "RuntimeException", "java.util"),
    ex("InputMismatchException", "NoSuchElementException", "java.util"),
    ex("IllegalFormatException", "IllegalArgumentException", "java.util"),
    ex("IllegalFormatConversionException", "IllegalFormatException", "java.util"),
    ex("MissingFormatArgumentException", "IllegalFormatException", "java.util"),
    ex("UnknownFormatConversionException", "IllegalFormatException", "java.util"),
    ex("DuplicateFormatFlagsException", "IllegalFormatException", "java.util"),
    ex("FormatFlagsConversionMismatchException", "IllegalFormatException", "java.util"),
    ex("IllegalFormatArgumentIndexException", "IllegalFormatException", "java.util"),
    ex("IllegalFormatFlagsException", "IllegalFormatException", "java.util"),
    ex("IllegalFormatPrecisionException", "IllegalFormatException", "java.util"),
    ex("IllegalFormatWidthException", "IllegalFormatException", "java.util"),
    ex("MissingFormatWidthException", "IllegalFormatException", "java.util"),
    ex("PatternSyntaxException", "IllegalArgumentException", "java.util.regex"),
    ex("IllegalCharsetNameException", "IllegalArgumentException", "java.nio.charset"),
    ex("UnsupportedCharsetException", "IllegalArgumentException", "java.nio.charset"),
    ex("UncheckedIOException", "RuntimeException", "java.io"),
    ex("DateTimeException", "RuntimeException", "java.time"),
    ex("DateTimeParseException", "DateTimeException", "java.time.format"),
    ex("UnsupportedTemporalTypeException", "DateTimeException", "java.time.temporal"),
    ex("ZoneRulesException", "DateTimeException", "java.time.zone"),
];

/// `BUILTIN_EXCEPTIONS` での位置
pub fn index_of(name: &str) -> Option<usize> {
    BUILTIN_EXCEPTIONS.iter().position(|e| e.name == name)
}

/// 組み込み例外 `name` が `ancestor` と同じか、その子孫なら true
pub fn is_subtype(name: &str, ancestor: &str) -> bool {
    let mut cur = name;
    loop {
        if cur == ancestor {
            return true;
        }
        match index_of(cur) {
            Some(i) if !BUILTIN_EXCEPTIONS[i].parent.is_empty() => cur = BUILTIN_EXCEPTIONS[i].parent,
            _ => return false,
        }
    }
}

/// 検査例外（`RuntimeException` と `Error` の子孫以外）なら true
pub fn is_checked(name: &str) -> bool {
    !is_subtype(name, "RuntimeException") && !is_subtype(name, "Error")
}
