//! Who has it when, worked out from a rota's patterns and swaps on its wall clock. A handover's
//! time of day becomes an instant by laravel-calendar's rule, Jiff's `Compatible`: a time the
//! clocks skip keeps the offset from before the change, so a 02:30 handover on the night they go
//! forward an hour happens at 03:30, and a time that happens twice is the first.

mod pattern;

use laravel::time::Timestamp;
use laravel::time::civil::Date;
use laravel::time::tz::TimeZone;
use serde::{Deserialize, Serialize};

pub use pattern::{MAX_DAYS, Pattern};

use crate::{Error, Member};

/// Days that go to `member` in place of the pattern's, `starts_on` to `ends_on`, both included.
/// A later swap wins over an earlier one on the days they share.
///
/// ```
/// # use laravel::time::civil::date;
/// # let jordans = laravel_rota::Member::new("household", "2");
/// let swap = laravel_rota::Swap::new(date(2027, 1, 16), date(2027, 1, 17), &jordans);
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Swap {
    pub starts_on: Date,
    pub ends_on: Date,
    pub member: Member,
}

impl Swap {
    /// `starts_on` to `ends_on`, both included, go to `member`.
    pub fn new(starts_on: Date, ends_on: Date, member: impl Into<Member>) -> Self {
        Self {
            starts_on,
            ends_on,
            member: member.into(),
        }
    }

    fn covers(&self, day: Date) -> bool {
        self.starts_on <= day && day <= self.ends_on
    }

    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.starts_on > self.ends_on {
            return Err(Error::InvalidSwap {
                reason: format!(
                    "it starts on {} after it ends, on {}",
                    self.starts_on, self.ends_on
                ),
                next: "give .swap(from, until, &member) its first day, then its last".to_owned(),
            });
        }
        Ok(())
    }
}

/// A run of days one member has: from the handover that gives it to them to the next one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Span {
    pub member: Member,
    pub starts_at: Timestamp,
    /// The next handover, `None` when the member has every day from here on.
    pub ends_at: Option<Timestamp>,
}

/// A rota's patterns and swaps, to read who has it when.
#[derive(Clone, Debug)]
pub(crate) struct Schedule {
    zone: TimeZone,
    /// Each started pattern, the earliest start first.
    patterns: Vec<Pattern>,
    /// In the order they were made.
    swaps: Vec<Swap>,
}

impl Schedule {
    pub(crate) fn new(zone: TimeZone, patterns: Vec<Pattern>, swaps: Vec<Swap>) -> Self {
        let mut patterns: Vec<Pattern> = patterns
            .into_iter()
            .filter(|pattern| pattern.starts_on().is_some())
            .collect();
        patterns.sort_by_key(Pattern::starts_on);
        Self {
            zone,
            patterns,
            swaps,
        }
    }

    /// The first day anyone has, `None` with no pattern.
    pub(crate) fn starts_on(&self) -> Option<Date> {
        self.patterns.first()?.starts_on()
    }

    fn pattern_on(&self, day: Date) -> Option<&Pattern> {
        self.patterns
            .iter()
            .rev()
            .find(|pattern| pattern.starts_on().is_some_and(|start| start <= day))
    }

    /// Who has `day` after its handover: its latest swap's member, or the pattern's. `None`
    /// before the first pattern starts.
    pub(crate) fn on(&self, day: Date) -> Option<&Member> {
        let pattern = self.pattern_on(day)?;
        match self.swap_on(day) {
            Some(swap) => Some(&swap.member),
            None => pattern.member_on(day),
        }
    }

    /// The swap that has `day`: the latest made of those that cover it.
    fn swap_on(&self, day: Date) -> Option<&Swap> {
        self.swaps.iter().rev().find(|swap| swap.covers(day))
    }

    /// When `day`'s member takes over: its pattern's handover time that day, in the rota's zone.
    pub(crate) fn handover(&self, day: Date) -> Option<Timestamp> {
        let pattern = self.pattern_on(day)?;
        let at = day.to_datetime(pattern.handover_time(day));
        self.zone.to_timestamp(at).ok()
    }

    /// The day whose member has it at `at`: the latest whose handover is at or before it.
    fn day_at(&self, at: Timestamp) -> Option<Date> {
        let today = at.to_zoned_datetime(self.zone.clone()).date();
        // A handover in a gap near midnight can land on the next day's clock, or the day
        // after's handover before this one's...
        (-1..=2)
            .rev()
            .filter_map(|n| step(today, n))
            .find(|day| self.handover(*day).is_some_and(|handover| handover <= at))
    }

    /// Who has it at `at`, and from when until when.
    pub(crate) fn at(&self, at: Timestamp) -> Option<Span> {
        self.span_of(self.day_at(at)?)
    }

    /// Every span that overlaps `from` to `until`, whole: the first may start before `from`, and
    /// the last end after `until`.
    pub(crate) fn between(&self, from: Timestamp, until: Timestamp) -> Vec<Span> {
        let first = self.day_at(from).or_else(|| self.starts_on());
        let mut spans = Vec::new();
        let mut day = first.filter(|day| self.handover(*day).is_some_and(|at| at < until));
        while let Some(current) = day {
            let Some(span) = self.span_of(current) else {
                break;
            };
            let ends_at = span.ends_at;
            spans.push(span);
            day = self
                .next_change(current)
                .filter(|_| ends_at.is_some_and(|ends_at| ends_at < until));
        }
        spans
    }

    /// The span that `day`'s member has it in.
    fn span_of(&self, day: Date) -> Option<Span> {
        let member = self.on(day)?.clone();
        let starts_at = self.handover(self.run_start(day))?;
        let ends_at = self.next_change(day).and_then(|next| self.handover(next));
        Some(Span {
            member,
            starts_at,
            ends_at,
        })
    }

    /// Whether `day`'s pattern is `member`'s alone, so they have each of its days no swap has,
    /// until the next pattern or swap starts.
    fn alone(&self, day: Date, member: &Member) -> bool {
        self.pattern_on(day)
            .is_some_and(|pattern| pattern.members() == std::slice::from_ref(member))
    }

    /// The first day after `day` that's someone else's, `None` when none ever is.
    fn next_change(&self, day: Date) -> Option<Date> {
        let member = self.on(day)?;
        let mut next = step(day, 1)?;
        loop {
            if self.on(next) != Some(member) {
                return Some(next);
            }
            // Past the days they surely keep, rather than a day at a time, however many years
            // that is: under a swap, to its end or the next swap's start, and in a pattern of
            // theirs alone, to the next pattern's or swap's start...
            let swaps = self.swaps.iter().map(|swap| swap.starts_on);
            next = match self.swap_on(next) {
                Some(swap) => swaps
                    .chain(step(swap.ends_on, 1))
                    .filter(|start| *start > next)
                    .min()?,
                None if self.alone(next, member) => {
                    let patterns = self.patterns.iter().filter_map(Pattern::starts_on);
                    swaps.chain(patterns).filter(|start| *start > next).min()?
                }
                None => step(next, 1)?,
            };
        }
    }

    /// The first day of the run of days that `day`'s member has.
    fn run_start(&self, day: Date) -> Date {
        let member = self.on(day);
        let mut first = day;
        loop {
            let Some(before) = step(first, -1) else {
                return first;
            };
            if self.on(before) != member {
                return first;
            }
            // Back to where the days they surely kept start: the start of the swap that has
            // them, or of a pattern of theirs alone, but no further than the day after a swap
            // that ends before them...
            let ended = self
                .swaps
                .iter()
                .filter(|swap| swap.ends_on < before)
                .filter_map(|swap| step(swap.ends_on, 1));
            first = match (self.swap_on(before), member) {
                (Some(swap), _) => ended.fold(swap.starts_on, Ord::max),
                (None, Some(member)) if self.alone(before, member) => {
                    let pattern = self.pattern_on(before).and_then(Pattern::starts_on);
                    ended.chain(pattern).max().unwrap_or(before)
                }
                _ => before,
            };
        }
    }
}

/// `day` moved by `days`, `None` past the calendar's ends.
fn step(day: Date, days: i64) -> Option<Date> {
    day.checked_add(laravel::time::Span::new().days(days)).ok()
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::{Time, Weekday, date, time};

    use super::*;

    fn homes() -> (Member, Member) {
        (Member::new("household", "1"), Member::new("household", "2"))
    }

    fn zone(name: &str) -> TimeZone {
        TimeZone::get(name).unwrap()
    }

    fn instant(at: &str) -> Timestamp {
        at.parse().unwrap()
    }

    /// Every other weekend from Friday 17:00 to Monday 08:30, in London, from Monday 4 January
    /// 2027: `b` has the weekends of 8, 22 January and so on.
    fn custody(swaps: Vec<Swap>) -> Schedule {
        let (a, b) = homes();
        let pattern = Pattern::every_other_weekend(&a, &b)
            .starting(date(2027, 1, 4))
            .handover_at(time(17, 0, 0, 0))
            .handover_on(Weekday::Monday, time(8, 30, 0, 0));
        Schedule::new(zone("Europe/London"), vec![pattern], swaps)
    }

    #[test]
    fn a_day_is_its_members_after_its_handover() {
        let (a, b) = homes();
        let schedule = custody(vec![]);

        assert_eq!(
            schedule.on(date(2027, 1, 8)),
            Some(&b),
            "Friday's handover gives it to b"
        );
        assert_eq!(schedule.on(date(2027, 1, 11)), Some(&a));
        assert_eq!(
            schedule.on(date(2027, 1, 3)),
            None,
            "before the rota starts"
        );

        let friday = schedule.at(instant("2027-01-08T16:59:59Z")).unwrap();
        assert_eq!(friday.member, a);
        assert_eq!(
            schedule.at(instant("2027-01-08T17:00:00Z")).unwrap().member,
            b
        );
        assert_eq!(schedule.at(instant("2027-01-04T08:29:00Z")), None);
    }

    #[test]
    fn a_span_runs_from_handover_to_handover() {
        let (a, b) = homes();
        let schedule = custody(vec![]);

        let weekend = schedule.at(instant("2027-01-09T12:00:00Z")).unwrap();
        assert_eq!(weekend.member, b);
        assert_eq!(weekend.starts_at, instant("2027-01-08T17:00:00Z"));
        assert_eq!(weekend.ends_at, Some(instant("2027-01-11T08:30:00Z")));

        let weeks = schedule.at(instant("2027-01-11T09:00:00Z")).unwrap();
        assert_eq!(weeks.member, a);
        assert_eq!(weeks.starts_at, instant("2027-01-11T08:30:00Z"));
        assert_eq!(weeks.ends_at, Some(instant("2027-01-22T17:00:00Z")));

        let first = schedule.at(instant("2027-01-04T09:00:00Z")).unwrap();
        assert_eq!(
            first.starts_at,
            instant("2027-01-04T08:30:00Z"),
            "the rota's start"
        );
    }

    #[test]
    fn between_gives_every_span_that_overlaps_whole() {
        let (a, b) = homes();
        let schedule = custody(vec![]);

        let spans = schedule.between(
            instant("2027-01-09T00:00:00Z"),
            instant("2027-01-23T00:00:00Z"),
        );

        let who: Vec<_> = spans.iter().map(|span| &span.member).collect();
        assert_eq!(who, [&b, &a, &b]);
        assert_eq!(spans[0].starts_at, instant("2027-01-08T17:00:00Z"));
        assert_eq!(spans[2].ends_at, Some(instant("2027-01-25T08:30:00Z")));

        let before = schedule.between(
            instant("2026-12-01T00:00:00Z"),
            instant("2027-01-05T00:00:00Z"),
        );
        assert_eq!(before.len(), 1, "from the rota's start");
        assert_eq!(before[0].starts_at, instant("2027-01-04T08:30:00Z"));
        assert!(
            schedule
                .between(
                    instant("2026-12-01T00:00:00Z"),
                    instant("2027-01-04T08:30:00Z")
                )
                .is_empty(),
            "until is left out"
        );
    }

    #[test]
    fn a_swap_gives_its_days_to_its_member_at_their_handovers() {
        let (a, b) = homes();
        // b gives a the Saturday of their weekend, and a gives b the Sunday after a week...
        let schedule = custody(vec![
            Swap::new(date(2027, 1, 9), date(2027, 1, 9), &a),
            Swap::new(date(2027, 1, 17), date(2027, 1, 17), &b),
        ]);

        assert_eq!(schedule.on(date(2027, 1, 9)), Some(&a));
        let spans = schedule.between(
            instant("2027-01-08T00:00:00Z"),
            instant("2027-01-19T00:00:00Z"),
        );
        let runs: Vec<_> = spans
            .iter()
            .map(|span| (span.member.member_id.as_str(), span.starts_at.to_string()))
            .collect();
        assert_eq!(
            runs,
            [
                ("1", "2027-01-04T08:30:00Z".to_owned()),
                ("2", "2027-01-08T17:00:00Z".to_owned()),
                ("1", "2027-01-09T17:00:00Z".to_owned()),
                ("2", "2027-01-10T17:00:00Z".to_owned()),
                ("1", "2027-01-11T08:30:00Z".to_owned()),
                ("2", "2027-01-17T17:00:00Z".to_owned()),
                ("1", "2027-01-18T08:30:00Z".to_owned()),
            ]
        );
    }

    #[test]
    fn a_later_swap_wins_on_the_days_they_share() {
        let (a, b) = homes();
        let schedule = custody(vec![
            Swap::new(date(2027, 1, 12), date(2027, 1, 14), &b),
            Swap::new(date(2027, 1, 13), date(2027, 1, 13), &a),
        ]);

        assert_eq!(schedule.on(date(2027, 1, 12)), Some(&b));
        assert_eq!(schedule.on(date(2027, 1, 13)), Some(&a));
        assert_eq!(schedule.on(date(2027, 1, 14)), Some(&b));
    }

    #[test]
    fn a_new_pattern_takes_over_from_its_start_and_the_past_keeps_the_old_one() {
        let (a, b) = homes();
        let old = Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4));
        let new = Pattern::two_two_three(&a, &b).starting(date(2027, 2, 1));
        let schedule = Schedule::new(zone("UTC"), vec![new, old], vec![]);

        assert_eq!(
            schedule.on(date(2027, 1, 27)),
            Some(&b),
            "the old fortnight"
        );
        assert_eq!(schedule.on(date(2027, 2, 3)), Some(&b), "2-2-3's Wednesday");
        // b's week ends on Sunday 31 January and 2-2-3 gives a Monday 1 February...
        let span = schedule.at(instant("2027-01-30T12:00:00Z")).unwrap();
        assert_eq!(span.ends_at, Some(instant("2027-02-01T00:00:00Z")));
    }

    #[test]
    fn spans_merge_across_a_change_that_keeps_the_member() {
        let (a, b) = homes();
        let old = Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4));
        // From Monday 11 January, still b's week, a new handover time...
        let new = Pattern::week_on_week_off(&a, &b)
            .anchored_on(date(2027, 1, 4))
            .starting(date(2027, 1, 13))
            .handover_at(time(18, 0, 0, 0));
        let schedule = Schedule::new(zone("UTC"), vec![old, new], vec![]);

        let span = schedule.at(instant("2027-01-14T12:00:00Z")).unwrap();
        assert_eq!(span.member, b);
        assert_eq!(span.starts_at, instant("2027-01-11T00:00:00Z"));
        assert_eq!(span.ends_at, Some(instant("2027-01-18T18:00:00Z")));
    }

    #[test]
    fn a_member_with_every_day_has_a_span_with_no_end_until_something_changes() {
        let (a, b) = homes();
        let alone = Pattern::cycle([&a]).starting(date(2027, 1, 4));
        let schedule = Schedule::new(zone("UTC"), vec![alone.clone()], vec![]);
        let span = schedule.at(instant("2030-06-01T00:00:00Z")).unwrap();
        assert_eq!(span.starts_at, instant("2027-01-04T00:00:00Z"));
        assert_eq!(span.ends_at, None);

        // Years of the same member, jumped over, to a swap and a new pattern...
        let schedule = Schedule::new(
            zone("UTC"),
            vec![alone, Pattern::cycle([&b]).starting(date(2040, 1, 1))],
            vec![Swap::new(date(2035, 3, 1), date(2035, 3, 2), &b)],
        );
        let span = schedule.at(instant("2030-06-01T00:00:00Z")).unwrap();
        assert_eq!(span.ends_at, Some(instant("2035-03-01T00:00:00Z")));
        let after = schedule.at(instant("2036-01-01T00:00:00Z")).unwrap();
        assert_eq!(after.starts_at, instant("2035-03-03T00:00:00Z"));
        assert_eq!(after.ends_at, Some(instant("2040-01-01T00:00:00Z")));
    }

    #[test]
    fn a_handover_stays_at_its_time_of_day_across_clock_changes() {
        let (a, b) = homes();
        let daily = Pattern::cycle([&a, &b])
            .starting(date(2027, 3, 1))
            .handover_at(time(17, 0, 0, 0));
        let schedule = Schedule::new(zone("Europe/London"), vec![daily], vec![]);

        // Before and after the clocks go forward on Sunday 28 March 2027...
        assert_eq!(
            schedule.handover(date(2027, 3, 27)),
            Some(instant("2027-03-27T17:00:00Z"))
        );
        assert_eq!(
            schedule.handover(date(2027, 3, 28)),
            Some(instant("2027-03-28T16:00:00Z"))
        );
        // ...and back on Sunday 31 October.
        assert_eq!(
            schedule.handover(date(2027, 10, 30)),
            Some(instant("2027-10-30T16:00:00Z"))
        );
        assert_eq!(
            schedule.handover(date(2027, 10, 31)),
            Some(instant("2027-10-31T17:00:00Z"))
        );
    }

    #[test]
    fn a_handover_the_clocks_skip_keeps_the_offset_from_before() {
        let (a, b) = homes();
        let at = |zone_name: &str, start, at| {
            let pattern = Pattern::cycle([&a, &b]).starting(start).handover_at(at);
            Schedule::new(zone(zone_name), vec![pattern], vec![])
        };

        // London skips 01:00 to 02:00 on 28 March 2027: 01:30 GMT is 02:30 BST.
        let london = at("Europe/London", date(2027, 3, 1), time(1, 30, 0, 0));
        assert_eq!(
            london.handover(date(2027, 3, 28)),
            Some(instant("2027-03-28T01:30:00Z"))
        );
        // At 02:15 BST, after 01:30 on the clock but before the handover, it's still the day
        // before's member.
        let before = london.at(instant("2027-03-28T01:15:00Z")).unwrap();
        assert_eq!(before.member, london.on(date(2027, 3, 27)).unwrap().clone());

        // New York skips 02:00 to 03:00 on 14 March 2027: 02:30 EST is 03:30 EDT.
        let new_york = at("America/New_York", date(2027, 3, 1), time(2, 30, 0, 0));
        assert_eq!(
            new_york.handover(date(2027, 3, 14)),
            Some(instant("2027-03-14T07:30:00Z"))
        );

        // Santiago skips midnight to 01:00 on Sunday 5 September 2027: a midnight handover is at
        // 01:00, still on that day.
        let santiago = at("America/Santiago", date(2027, 8, 1), Time::midnight());
        let handover = santiago.handover(date(2027, 9, 5)).unwrap();
        let local = handover.to_zoned_datetime(zone("America/Santiago"));
        assert_eq!(
            (local.date(), local.time()),
            (date(2027, 9, 5), time(1, 0, 0, 0))
        );
        assert_eq!(
            santiago.at(handover).unwrap().member,
            santiago.on(date(2027, 9, 5)).unwrap().clone()
        );
    }

    #[test]
    fn a_handover_at_a_time_that_happens_twice_is_the_first() {
        let (a, b) = homes();
        let pattern = Pattern::cycle([&a, &b])
            .starting(date(2027, 10, 1))
            .handover_at(time(1, 30, 0, 0));
        let london = Schedule::new(zone("Europe/London"), vec![pattern], vec![]);
        let sunday = london.on(date(2027, 10, 31)).unwrap().clone();

        // 01:30 happens at 00:30 UTC (BST) and again at 01:30 UTC (GMT) on 31 October 2027.
        assert_eq!(
            london.handover(date(2027, 10, 31)),
            Some(instant("2027-10-31T00:30:00Z"))
        );
        assert_ne!(
            london.at(instant("2027-10-31T00:15:00Z")).unwrap().member,
            sunday
        );
        assert_eq!(
            london.at(instant("2027-10-31T00:45:00Z")).unwrap().member,
            sunday
        );
        // The second 01:15, on the clock before 01:30, is after the handover.
        assert_eq!(
            london.at(instant("2027-10-31T01:15:00Z")).unwrap().member,
            sunday
        );

        // New York's 01:30 happens twice on 7 November 2027: the first is EDT.
        let pattern = Pattern::cycle([&a, &b])
            .starting(date(2027, 11, 1))
            .handover_at(time(1, 30, 0, 0));
        let new_york = Schedule::new(zone("America/New_York"), vec![pattern], vec![]);
        assert_eq!(
            new_york.handover(date(2027, 11, 7)),
            Some(instant("2027-11-07T05:30:00Z"))
        );
    }

    #[test]
    fn a_span_is_as_long_as_its_wall_clock_days() {
        let (a, b) = homes();
        let week = Pattern::week_on_week_off(&a, &b)
            .starting(date(2027, 3, 22))
            .handover_at(time(17, 0, 0, 0));
        let london = Schedule::new(zone("Europe/London"), vec![week], vec![]);

        // Monday 22 March 17:00 GMT to Monday 29 March 17:00 BST: an hour short of a week.
        let span = london.at(instant("2027-03-25T12:00:00Z")).unwrap();
        assert_eq!(span.starts_at, instant("2027-03-22T17:00:00Z"));
        assert_eq!(span.ends_at, Some(instant("2027-03-29T16:00:00Z")));
    }

    /// The spans jump across a swap's days rather than walk them, so check them against a walk:
    /// each run of one member's days, through swaps inside, over and after one another.
    #[test]
    fn spans_jump_across_swaps_to_where_a_walk_finds_the_member_changes() {
        let (a, b) = homes();
        let c = Member::new("household", "3");
        let schedule = custody(vec![
            Swap::new(date(2027, 1, 10), date(2027, 6, 30), &c),
            Swap::new(date(2027, 2, 1), date(2027, 2, 3), &b),
            Swap::new(date(2027, 1, 5), date(2027, 1, 20), &a),
            Swap::new(date(2027, 3, 1), date(2027, 3, 1), &c),
            Swap::new(date(2027, 6, 20), date(2027, 7, 10), &b),
        ]);
        let mut runs: Vec<(Date, Member)> = Vec::new();
        let mut day = date(2027, 1, 4);
        while day <= date(2027, 8, 31) {
            let member = schedule.on(day).unwrap();
            if runs.last().is_none_or(|(_, last)| last != member) {
                runs.push((day, member.clone()));
            }
            day = step(day, 1).unwrap();
        }
        let walked: Vec<Span> = runs
            .windows(2)
            .map(|pair| Span {
                member: pair[0].1.clone(),
                starts_at: schedule.handover(pair[0].0).unwrap(),
                ends_at: schedule.handover(pair[1].0),
            })
            .collect();

        let until = schedule.handover(runs.last().unwrap().0).unwrap();
        assert_eq!(schedule.between(walked[0].starts_at, until), walked);
        // ...and from inside each run, back to its start.
        for span in &walked {
            let hour = laravel::time::Span::new().hours(1);
            let inside = span.ends_at.unwrap().checked_sub(hour).unwrap();
            assert_eq!(schedule.at(inside).as_ref(), Some(span));
        }
    }

    #[test]
    fn a_swap_that_ends_before_it_starts_is_refused() {
        let (a, _) = homes();
        let swap = Swap::new(date(2027, 1, 10), date(2027, 1, 9), &a);

        assert!(matches!(swap.check(), Err(Error::InvalidSwap { .. })));
        assert!(
            Swap::new(date(2027, 1, 9), date(2027, 1, 9), &a)
                .check()
                .is_ok()
        );
    }
}
