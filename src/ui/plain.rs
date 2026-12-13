use crate::status::{Status, clock};

#[derive(Default)]
pub struct Plain {
    last_chunk: Option<usize>,
    last_tenth: Option<usize>,
}

impl Plain {
    pub fn show(&mut self, status: &Status) {
        if status.listening {
            if self.last_chunk != Some(status.chunk) && status.elapsed > 0.0 {
                self.last_chunk = Some(status.chunk);
                let about = if status.exact_total { "" } else { "~" };
                eprintln!(
                    "[{}/{}] {} / {about}{}  {}",
                    status.chunk + 1,
                    status.chunks,
                    clock(status.elapsed),
                    clock(status.total),
                    status.current
                );
            }
            return;
        }
        if let Some(saving) = &status.saving {
            let tenth = saving.done * 10 / saving.total.max(1);
            if self.last_tenth != Some(tenth) {
                self.last_tenth = Some(tenth);
                eprintln!("{}: {}%", saving.name, tenth * 10);
            }
        }
    }
}
