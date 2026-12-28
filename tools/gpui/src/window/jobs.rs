use super::*;

#[derive(Default)]
pub(super) struct Jobs {
    progress: Option<&'static str>,
    feedback: Option<(String, bool, Task<()>)>,
}

impl Jobs {
    pub(super) fn busy(&self) -> bool {
        self.progress.is_some()
    }

    pub(super) fn progress(&self) -> Option<&'static str> {
        self.progress.filter(|title| !title.is_empty())
    }

    pub(super) fn status(&self) -> Option<(&str, bool)> {
        self.progress().map(|title| (title, false)).or_else(|| {
            self.feedback
                .as_ref()
                .map(|(msg, error, _)| (msg.as_str(), *error))
        })
    }

    pub(super) fn dismiss(&mut self) {
        self.feedback = None;
    }
}

pub(super) trait TaskWindow: Sized + 'static {
    fn jobs(&mut self) -> &mut Jobs;

    fn task_error(&mut self, error: anyhow::Error, w: &mut Window, cx: &mut Context<Self>);

    fn show_notice(&mut self, message: String, error: bool, cx: &mut Context<Self>) {
        let timer = cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_secs(if error { 8 } else { 3 })).await;
            let _ = this.update(cx, |app, cx| {
                app.jobs().dismiss();
                cx.notify();
            });
        });
        self.jobs().feedback = Some((message, error, timer));
        cx.notify();
    }

    fn submit<T: Send + 'static>(
        &mut self,
        title: &'static str,
        work: impl FnOnce() -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let jobs = self.jobs();
        if jobs.busy() {
            return;
        }
        jobs.progress = Some(title);
        if !title.is_empty() {
            jobs.dismiss();
        }
        cx.notify();
        let task = cx.background_executor().spawn(async move { work() });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |app, w, cx| {
                app.jobs().progress = None;
                match result {
                    Ok(value) => done(app, value, w, cx),
                    Err(error) => app.task_error(error, w, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
