//! Many small files at once.
//!
//! Opening a file is mostly waiting: for the file system, and for whatever else watches it, such
//! as a virus scanner. One after the other, thousands of small files take longer than a film.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// How many files are waited for at the same time.
const AT_ONCE: usize = 16;
/// Fewer than this aren't worth the threads.
pub const FEW: usize = 8;

/// Does `job` for 0, 1, 2 and so on below `count`, several at once, and gives the results in
/// order. After a failure no more are started, and the first failure is given.
pub fn all<T: Send, E: Send>(
    count: usize,
    job: impl Fn(usize) -> Result<T, E> + Sync,
) -> Result<Vec<T>, E> {
    if count < FEW {
        return (0..count).map(job).collect();
    }
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, Result<T, E>)> = thread::scope(|scope| {
        let work = || {
            let mut done = Vec::new();
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= count {
                    return done;
                }
                let result = job(index);
                if result.is_err() {
                    next.store(count, Ordering::Relaxed);
                }
                done.push((index, result));
            }
        };
        let threads: Vec<_> = (0..AT_ONCE.min(count)).map(|_| scope.spawn(work)).collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap_or_default())
            .collect()
    });
    done.sort_unstable_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_come_in_order_and_a_failure_is_not_lost() {
        let squares = all(1000, |index| Ok::<_, ()>(index * index)).unwrap();
        assert!(
            squares
                .iter()
                .enumerate()
                .all(|(index, square)| *square == index * index)
        );
        assert_eq!(squares.len(), 1000);
        let job = |index| if index == 500 { Err(index) } else { Ok(()) };
        assert_eq!(all(1000, job), Err(500));
        assert_eq!(
            all(3, |index| if index == 1 { Err(index) } else { Ok(()) }),
            Err(1)
        );
    }
}
