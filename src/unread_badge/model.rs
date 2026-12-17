use crate::server::ServerUrl;

/// How many sessions the badge counts: each `(server, session)` pair once,
/// however many windows show it. The same session id on two servers is
/// two sessions.
pub fn total(windows: impl IntoIterator<Item = (ServerUrl, Vec<String>)>) -> usize {
    let mut counted: Vec<(ServerUrl, String)> = Vec::new();
    for (server, sessions) in windows {
        for session in sessions {
            let pair = (server.clone(), session);
            if !counted.contains(&pair) {
                counted.push(pair);
            }
        }
    }
    counted.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> ServerUrl {
        ServerUrl::parse(text).expect("server URL")
    }

    #[test]
    fn a_session_counts_once_per_server() {
        let (one, two) = (url("http://127.0.0.1:1"), url("http://127.0.0.1:2"));
        let windows = vec![
            (one.clone(), vec!["a".to_owned(), "b".to_owned()]),
            (one, vec!["a".to_owned()]),
            (two, vec!["a".to_owned()]),
        ];
        assert_eq!(total(windows), 3);
    }

    #[test]
    fn nothing_counts_zero() {
        assert_eq!(total(Vec::new()), 0);
    }
}
