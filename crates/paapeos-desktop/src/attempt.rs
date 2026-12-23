//! Something done away from the window's loop that must tell it how it
//! ended, even when it ends without an answer: its task panicked, or was
//! dropped. Until it is told, the window shows "Connecting" and takes no
//! other attempt.

/// What a task owes the window's loop. It is told once: what the task
/// [answers](Owed::answer), or, when it is dropped before that, what it was
/// made with.
///
/// # Examples
///
/// ```
/// use paapeos_desktop::attempt::Owed;
/// use std::sync::mpsc;
///
/// let (told, heard) = mpsc::channel();
/// let told_too = told.clone();
/// Owed::new("nothing came of it", move |end| told.send(end).unwrap()).answer("signed in");
/// drop(Owed::new("nothing came of it", move |end| told_too.send(end).unwrap()));
/// assert_eq!(heard.iter().collect::<Vec<_>>(), ["signed in", "nothing came of it"]);
/// ```
pub struct Owed<T, F: FnOnce(T)>(Option<(T, F)>);

impl<T, F: FnOnce(T)> Owed<T, F> {
    /// Owes an answer: `unanswered` stands for one that never comes, and
    /// `tell` hands either to the window's loop.
    #[must_use]
    pub fn new(unanswered: T, tell: F) -> Owed<T, F> {
        Owed(Some((unanswered, tell)))
    }

    /// Tells `answer`, and owes nothing any more.
    pub fn answer(mut self, answer: T) {
        if let Some((_, tell)) = self.0.take() {
            tell(answer);
        }
    }
}

impl<T, F: FnOnce(T)> Drop for Owed<T, F> {
    fn drop(&mut self) {
        if let Some((unanswered, tell)) = self.0.take() {
            tell(unanswered);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    type Ends = Arc<Mutex<Vec<&'static str>>>;

    fn owed() -> (Owed<&'static str, impl FnOnce(&'static str)>, Ends) {
        let ends = Ends::default();
        let told = ends.clone();
        let owed = Owed::new("unanswered", move |end| told.lock().unwrap().push(end));
        (owed, ends)
    }

    #[tokio::test]
    async fn a_task_that_panics_still_ends_its_attempt() {
        let (owed, ends) = owed();
        let task = tokio::spawn(async move {
            let _owed = owed;
            tokio::task::yield_now().await;
            panic!("made to panic");
        });
        assert!(task.await.unwrap_err().is_panic());
        assert_eq!(*ends.lock().unwrap(), ["unanswered"]);

        // As on the phone, where an attempt has a thread of its own.
        let (owed, ends) = self::owed();
        let thread = std::thread::spawn(move || {
            let _owed = owed;
            panic!("made to panic");
        });
        assert!(thread.join().is_err());
        assert_eq!(*ends.lock().unwrap(), ["unanswered"]);
    }

    #[tokio::test]
    async fn a_task_that_answers_ends_its_attempt_once() {
        let (owed, ends) = owed();
        tokio::spawn(async move { owed.answer("answered") })
            .await
            .unwrap();
        assert_eq!(*ends.lock().unwrap(), ["answered"]);
    }

    #[tokio::test]
    async fn a_task_that_is_dropped_ends_its_attempt() {
        let (owed, ends) = owed();
        let task = tokio::spawn(async move {
            std::future::pending::<()>().await;
            owed.answer("answered");
        });
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(*ends.lock().unwrap(), ["unanswered"]);
    }
}
