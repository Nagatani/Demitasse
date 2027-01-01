//! 対応する予定のない、スレッドとネットワークの名前。
//!
//! 「未定義の型」と表示すると、書き間違いと区別できないので、対応していないことを伝える

use crate::imports::is_type_in;

const PREFIX: &str = "Demitasse は";
const THREAD: &str = "スレッドなどの並行処理";
const NETWORK: &str = "ネットワーク通信";

/// スレッドかネットワークの型なら、使えないことを伝えるメッセージ。
/// Demitasse が扱う型（`ConcurrentHashMap` など）や、自分で宣言した型かは、呼び出す側で先に調べておく
pub(crate) fn type_message(name: &str) -> Option<String> {
    // `Thread.State` や `HttpResponse.BodyHandlers`
    let outer = name.split('.').next().unwrap_or(name);
    let feature = match outer {
        "Thread" | "ThreadGroup" | "ThreadLocal" | "InheritableThreadLocal" | "ScopedValue" | "IllegalMonitorStateException"
        | "IllegalThreadStateException" | "Timer" | "TimerTask" => THREAD,
        "HttpClient" | "HttpRequest" | "HttpResponse" | "HttpHeaders" | "WebSocket" | "HttpTimeoutException"
        | "HttpConnectTimeoutException" | "SocketChannel" | "ServerSocketChannel" | "DatagramChannel" | "SocketFactory"
        | "SSLSocket" | "SSLSocketFactory" | "SSLContext" => NETWORK,
        _ if ["java.util.concurrent", "java.util.concurrent.atomic", "java.util.concurrent.locks"].iter().any(|p| is_type_in(p, outer)) => {
            THREAD
        }
        _ if is_type_in("java.net", outer) => NETWORK,
        _ => return None,
    };
    Some(message(outer, feature))
}

/// `lock.wait()` などの、`Object` のメソッド
pub(crate) fn method_message(name: &str, args: usize) -> Option<String> {
    let is_monitor = matches!((name, args), ("wait", 0..=2) | ("notify" | "notifyAll", 0));
    is_monitor.then(|| message(&format!("{name}()"), THREAD))
}

fn message(name: &str, feature: &str) -> String {
    format!("{PREFIX}{feature}に対応していないので、'{name}' は使えません")
}

/// このモジュールで作ったメッセージか
pub(crate) fn is_unsupported(message: &str) -> bool {
    message.starts_with(PREFIX)
}
