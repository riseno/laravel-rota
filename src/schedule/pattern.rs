use std::collections::BTreeMap;

use laravel::time::civil::{Date, Time, Weekday};
use laravel::time::{Span, Unit};
use serde::{Deserialize, Serialize};

use crate::{Error, Member};

/// The most days a cycle may have: four weeks.
pub const MAX_DAYS: usize = 28;

const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// A repeating cycle of 1 to 28 days, each with its member, from an anchor date, and the time of
/// day each day's member takes over. Start from a template, then say when it starts:
///
/// ```
/// use laravel::time::civil::{Weekday, date, time};
/// use laravel_rota::{Member, Pattern};
///
/// # let (park_road, jordans) = (Member::new("household", "1"), Member::new("household", "2"));
/// let pattern = Pattern::every_other_weekend(&park_road, &jordans)
///     .starting(date(2027, 1, 4))
///     .handover_at(time(17, 0, 0, 0))                     // Friday after school
///     .handover_on(Weekday::Monday, time(8, 30, 0, 0));   // Monday at drop-off
///
/// assert_eq!(pattern.member_on(date(2027, 1, 9)), Some(&jordans));    // the first Saturday
/// assert_eq!(pattern.member_on(date(2027, 1, 16)), Some(&park_road)); // the next
/// ```
///
/// A day belongs to the member who has it after that day's handover: the day's member takes over
/// at its handover time, and keeps it until the handover of the next day that's someone else's.
/// It's worked out on the wall clock of the rota's time zone, so a 17:00 handover stays at 17:00
/// across clock changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "Stored", try_from = "Stored")]
pub struct Pattern {
    /// Each member once, in the order they first have a day.
    members: Vec<Member>,
    /// Each day of the cycle, as its member's place in `members`.
    days: Vec<usize>,
    starts_on: Option<Date>,
    anchor_on: Option<Date>,
    /// The cycle starts on a Monday: the one on or before `starts_on`, unless it's anchored.
    weekly: bool,
    handover_at: Time,
    /// Each weekday's own handover time, Monday first.
    handover_on: [Option<Time>; 7],
}

impl Pattern {
    fn new(days: impl IntoIterator<Item = Member>, weekly: bool) -> Self {
        let mut pattern = Self {
            members: Vec::new(),
            days: Vec::new(),
            starts_on: None,
            anchor_on: None,
            weekly,
            handover_at: Time::midnight(),
            handover_on: [None; 7],
        };
        for member in days {
            let place = match pattern.members.iter().position(|known| *known == member) {
                Some(place) => place,
                None => {
                    pattern.members.push(member);
                    pattern.members.len() - 1
                }
            };
            pattern.days.push(place);
        }
        pattern
    }

    /// One member per day of the cycle, in order from the anchor: any cycle of 1 to 28 days.
    ///
    /// ```
    /// # use laravel_rota::{Member, Pattern};
    /// # let (sam, kim, alex) = (Member::new("user", "1"), Member::new("user", "2"), Member::new("user", "3"));
    /// let on_call = Pattern::cycle([&sam, &kim, &alex]);    // a day each, in turn
    /// ```
    pub fn cycle<M: Into<Member>>(days: impl IntoIterator<Item = M>) -> Self {
        Self::new(days.into_iter().map(Into::into), false)
    }

    /// Runs of days, each a member and how many days in a row they have: `2-2-5-5` is
    /// `[(&a, 2), (&b, 2), (&a, 5), (&b, 5)]`.
    ///
    /// ```
    /// # use laravel_rota::{Member, Pattern};
    /// # let (a, b) = (Member::new("household", "1"), Member::new("household", "2"));
    /// let pattern = Pattern::blocks([(&a, 2), (&b, 2), (&a, 5), (&b, 5)]);
    /// assert_eq!(pattern.cycle_length(), 14);
    /// ```
    pub fn blocks<M: Into<Member>>(blocks: impl IntoIterator<Item = (M, usize)>) -> Self {
        let days = blocks.into_iter().flat_map(|(member, days)| {
            let member: Member = member.into();
            std::iter::repeat_n(member, days)
        });
        Self::new(days, false)
    }

    /// A week, Monday first: the cycle starts on the Monday on or before the start.
    ///
    /// ```
    /// # use laravel_rota::{Member, Pattern};
    /// # let (a, b) = (Member::new("household", "1"), Member::new("household", "2"));
    /// let pattern = Pattern::weekly([&a, &a, &a, &b, &b, &b, &b]);   // Thursday to Sunday with b
    /// ```
    pub fn weekly<M: Into<Member>>(days: [M; 7]) -> Self {
        Self::new(days.map(Into::into), true)
    }

    /// Week on, week off: `first` has seven days from the anchor, then `second` has seven.
    ///
    /// ```
    /// # use laravel_rota::{Member, Pattern};
    /// # let (a, b) = (Member::new("household", "1"), Member::new("household", "2"));
    /// let pattern = Pattern::week_on_week_off(&a, &b);
    /// ```
    pub fn week_on_week_off(first: impl Into<Member>, second: impl Into<Member>) -> Self {
        Self::blocks([(first.into(), 7), (second.into(), 7)])
    }

    /// Every other weekend: `weekend` has Friday to Sunday of the start's week and of every other
    /// week after it, handing back on Monday, and `home` has the rest.
    ///
    /// ```
    /// # use laravel_rota::{Member, Pattern};
    /// # let (home, away) = (Member::new("household", "1"), Member::new("household", "2"));
    /// let pattern = Pattern::every_other_weekend(&home, &away);
    /// ```
    pub fn every_other_weekend(home: impl Into<Member>, weekend: impl Into<Member>) -> Self {
        let (home, weekend) = (home.into(), weekend.into());
        let mut days = vec![home.clone(); 14];
        days[4..7].fill(weekend);
        Self::new(days, true)
    }

    /// `member` has every `weekday`, and `home`, first as in
    /// [`every_other_weekend`](Self::every_other_weekend), has the rest.
    ///
    /// ```
    /// # use laravel::time::civil::{Weekday, date};
    /// # use laravel_rota::{Member, Pattern};
    /// # let (park_road, jordans) = (Member::new("household", "1"), Member::new("household", "2"));
    /// let pattern =
    ///     Pattern::fixed_weekday(&park_road, Weekday::Wednesday, &jordans).starting(date(2027, 1, 4));
    ///
    /// assert_eq!(pattern.member_on(date(2027, 1, 6)), Some(&jordans));    // a Wednesday
    /// assert_eq!(pattern.member_on(date(2027, 1, 7)), Some(&park_road));
    /// ```
    pub fn fixed_weekday(
        home: impl Into<Member>,
        weekday: Weekday,
        member: impl Into<Member>,
    ) -> Self {
        let mut days = vec![home.into(); 7];
        days[weekday.to_monday_zero_offset() as usize] = member.into();
        Self::new(days, true)
    }

    /// 2-2-3 over two weeks from a Monday: `first` has Monday and Tuesday, `second` Wednesday and
    /// Thursday, `first` Friday to Sunday, and the next week the other way round.
    ///
    /// ```
    /// # use laravel_rota::{Member, Pattern};
    /// # let (a, b) = (Member::new("household", "1"), Member::new("household", "2"));
    /// let pattern = Pattern::two_two_three(&a, &b);
    /// ```
    pub fn two_two_three(first: impl Into<Member>, second: impl Into<Member>) -> Self {
        let (a, b) = (first.into(), second.into());
        let days = [&a, &a, &b, &b, &a, &a, &a, &b, &b, &a, &a, &b, &b, &b];
        Self::new(days.map(Clone::clone), true)
    }

    /// The first day it's in effect. A weekly pattern's cycle starts on that week's Monday.
    ///
    /// ```
    /// # use laravel::time::civil::date;
    /// # use laravel_rota::{Member, Pattern};
    /// # let (a, b) = (Member::new("household", "1"), Member::new("household", "2"));
    /// let pattern = Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4));
    /// ```
    #[must_use]
    pub fn starting(mut self, day: Date) -> Self {
        self.starts_on = Some(day);
        self
    }

    /// The cycle's first day, when it isn't the start: to keep a rotation's turn across a change
    /// that starts mid-cycle, anchor the new pattern where the old one was.
    ///
    /// ```
    /// # use laravel::time::civil::date;
    /// # use laravel_rota::{Member, Pattern};
    /// # let (a, b) = (Member::new("household", "1"), Member::new("household", "2"));
    /// let pattern = Pattern::week_on_week_off(&a, &b)
    ///     .anchored_on(date(2027, 1, 4))
    ///     .starting(date(2027, 3, 1));
    /// ```
    #[must_use]
    pub fn anchored_on(mut self, day: Date) -> Self {
        self.anchor_on = Some(day);
        self
    }

    /// The time of day every handover happens, midnight by default.
    ///
    /// ```
    /// # use laravel::time::civil::time;
    /// # use laravel_rota::{Member, Pattern};
    /// # let (a, b) = (Member::new("household", "1"), Member::new("household", "2"));
    /// let pattern = Pattern::week_on_week_off(&a, &b).handover_at(time(17, 0, 0, 0));
    /// ```
    #[must_use]
    pub fn handover_at(mut self, at: Time) -> Self {
        self.handover_at = at;
        self
    }

    /// The time of day the handovers on `weekday` happen, such as Monday's at school drop-off.
    ///
    /// ```
    /// # use laravel::time::civil::{Weekday, time};
    /// # use laravel_rota::{Member, Pattern};
    /// # let (home, away) = (Member::new("household", "1"), Member::new("household", "2"));
    /// let pattern = Pattern::every_other_weekend(&home, &away)
    ///     .handover_at(time(17, 0, 0, 0))
    ///     .handover_on(Weekday::Monday, time(8, 30, 0, 0));
    /// ```
    #[must_use]
    pub fn handover_on(mut self, weekday: Weekday, at: Time) -> Self {
        self.handover_on[weekday.to_monday_zero_offset() as usize] = Some(at);
        self
    }

    /// The first day it's in effect.
    #[must_use]
    pub fn starts_on(&self) -> Option<Date> {
        self.starts_on
    }

    /// The cycle's first day: the anchor it was given, or the start, or for a weekly pattern the
    /// Monday on or before the start.
    #[must_use]
    pub fn anchor_on(&self) -> Option<Date> {
        self.anchor_on.or_else(|| {
            let start = self.starts_on?;
            if self.weekly {
                let back = Span::new().days(start.weekday().to_monday_zero_offset());
                start.checked_sub(back).ok()
            } else {
                Some(start)
            }
        })
    }

    /// How many days its cycle has.
    #[must_use]
    pub fn cycle_length(&self) -> usize {
        self.days.len()
    }

    /// Each member once, in the order they first have a day.
    #[must_use]
    pub fn members(&self) -> &[Member] {
        &self.members
    }

    /// The member `day` falls to by the cycle, before or after the start: `None` until it has a
    /// start or an anchor.
    #[must_use]
    pub fn member_on(&self, day: Date) -> Option<&Member> {
        let anchor = self.anchor_on()?;
        let length = i64::try_from(self.days.len()).ok().filter(|n| *n > 0)?;
        let since = i64::from(anchor.until((Unit::Day, day)).ok()?.get_days());
        let place = self.days[usize::try_from(since.rem_euclid(length)).ok()?];
        self.members.get(place)
    }

    /// The time of day the handover on `day` happens, if its member changes then.
    #[must_use]
    pub fn handover_time(&self, day: Date) -> Time {
        self.handover_on[day.weekday().to_monday_zero_offset() as usize].unwrap_or(self.handover_at)
    }

    /// Its start, or why it can't be saved: it needs a cycle of 1 to 28 days and a start.
    pub(crate) fn check(&self) -> Result<Date, Error> {
        if self.days.is_empty() || self.days.len() > MAX_DAYS {
            return Err(Error::InvalidPattern {
                reason: format!("a cycle has 1 to {MAX_DAYS} days, not {}", self.days.len()),
                next: format!("give it a member for each of 1 to {MAX_DAYS} days"),
            });
        }
        self.starts_on.ok_or_else(|| Error::InvalidPattern {
            reason: "it has no start".to_owned(),
            next: "say when it starts with .starting(date)".to_owned(),
        })
    }
}

/// How a pattern is stored and sent: its anchor worked out, and only the weekdays with their own
/// handover time.
#[derive(Serialize, Deserialize)]
struct Stored {
    starts_on: Option<Date>,
    anchor_on: Option<Date>,
    members: Vec<Member>,
    days: Vec<usize>,
    handover_at: Time,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    handover_on: BTreeMap<String, Time>,
}

impl From<Pattern> for Stored {
    fn from(pattern: Pattern) -> Self {
        Self {
            starts_on: pattern.starts_on,
            anchor_on: pattern.anchor_on(),
            handover_on: WEEKDAYS
                .iter()
                .zip(pattern.handover_on)
                .filter_map(|(name, at)| Some(((*name).to_owned(), at?)))
                .collect(),
            members: pattern.members,
            days: pattern.days,
            handover_at: pattern.handover_at,
        }
    }
}

impl TryFrom<Stored> for Pattern {
    type Error = String;

    fn try_from(stored: Stored) -> Result<Self, String> {
        if let Some(place) = stored
            .days
            .iter()
            .find(|place| **place >= stored.members.len())
        {
            return Err(format!(
                "day member {place} isn't one of the pattern's members"
            ));
        }
        let mut handover_on = [None; 7];
        for (name, at) in stored.handover_on {
            let day = WEEKDAYS
                .iter()
                .position(|weekday| *weekday == name)
                .ok_or_else(|| format!("`{name}` isn't a weekday"))?;
            handover_on[day] = Some(at);
        }
        // Its members from its days, as a template's are: each once, and none without a day, so
        // a member listed with no day doesn't join a rota with it...
        let days = stored
            .days
            .iter()
            .map(|place| stored.members[*place].clone());
        Ok(Self {
            starts_on: stored.starts_on,
            anchor_on: stored.anchor_on,
            handover_at: stored.handover_at,
            handover_on,
            ..Self::new(days, false)
        })
    }
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::{Weekday, date, time};

    use super::*;

    fn homes() -> (Member, Member) {
        (Member::new("household", "1"), Member::new("household", "2"))
    }

    /// The members of `days` days from `from`, as 'a' and 'b'.
    fn run(pattern: &Pattern, from: Date, days: i64) -> String {
        (0..days)
            .map(|n| {
                let day = from.checked_add(Span::new().days(n)).unwrap();
                match pattern.member_on(day).unwrap().member_id.as_str() {
                    "1" => 'a',
                    _ => 'b',
                }
            })
            .collect()
    }

    #[test]
    fn the_templates_cycles() {
        let (a, b) = homes();
        let monday = date(2027, 1, 4);
        let cases = [
            (Pattern::week_on_week_off(&a, &b), "aaaaaaabbbbbbbaaaaaaa"),
            (
                Pattern::every_other_weekend(&a, &b),
                "aaaabbbaaaaaaaaaaabbb",
            ),
            (Pattern::two_two_three(&a, &b), "aabbaaabbaabbbaabbaaa"),
            (
                Pattern::fixed_weekday(&a, Weekday::Wednesday, &b),
                "aabaaaaaabaaaaaabaaaa",
            ),
            (
                Pattern::blocks([(&a, 2), (&b, 2), (&a, 5), (&b, 5)]),
                "aabbaaaaabbbbbaabbaaa",
            ),
            (
                Pattern::weekly([&a, &a, &a, &b, &b, &b, &b]),
                "aaabbbbaaabbbbaaabbbb",
            ),
        ];
        for (pattern, expected) in cases {
            assert_eq!(run(&pattern.starting(monday), monday, 21), expected);
        }
    }

    #[test]
    fn a_weekly_pattern_starts_its_cycle_on_the_monday_of_its_start() {
        let (a, b) = homes();
        let thursday = date(2027, 1, 7);
        let pattern = Pattern::every_other_weekend(&a, &b).starting(thursday);

        assert_eq!(pattern.anchor_on(), Some(date(2027, 1, 4)));
        assert_eq!(
            run(&pattern, thursday, 4),
            "abbb",
            "that week's weekend is b's"
        );

        let sunday = Pattern::fixed_weekday(&a, Weekday::Sunday, &b).starting(date(2027, 1, 10));
        assert_eq!(sunday.anchor_on(), Some(date(2027, 1, 4)));
        assert_eq!(sunday.member_on(date(2027, 1, 10)), Some(&b));
    }

    #[test]
    fn a_fortnight_starts_on_its_start_unless_anchored() {
        let (a, b) = homes();
        let wednesday = date(2027, 1, 6);
        let started = Pattern::week_on_week_off(&a, &b).starting(wednesday);
        assert_eq!(started.anchor_on(), Some(wednesday));
        assert_eq!(run(&started, wednesday, 8), "aaaaaaab");

        let anchored = Pattern::week_on_week_off(&a, &b)
            .anchored_on(date(2027, 1, 4))
            .starting(wednesday);
        assert_eq!(
            run(&anchored, wednesday, 6),
            "aaaaab",
            "the turn kept from Monday"
        );
    }

    #[test]
    fn days_before_the_anchor_follow_the_cycle_backwards() {
        let (a, b) = homes();
        let pattern = Pattern::week_on_week_off(&a, &b).starting(date(2027, 1, 4));

        assert_eq!(pattern.member_on(date(2027, 1, 3)), Some(&b));
        assert_eq!(pattern.member_on(date(2026, 12, 28)), Some(&b));
        assert_eq!(pattern.member_on(date(2026, 12, 21)), Some(&a));
    }

    #[test]
    fn each_weekday_may_have_its_own_handover_time() {
        let (a, b) = homes();
        let pattern = Pattern::every_other_weekend(&a, &b)
            .handover_at(time(17, 0, 0, 0))
            .handover_on(Weekday::Monday, time(8, 30, 0, 0));

        assert_eq!(pattern.handover_time(date(2027, 1, 8)), time(17, 0, 0, 0));
        assert_eq!(pattern.handover_time(date(2027, 1, 11)), time(8, 30, 0, 0));
        assert_eq!(
            Pattern::cycle([&a]).handover_time(date(2027, 1, 11)),
            Time::midnight(),
            "midnight by default"
        );
    }

    #[test]
    fn a_pattern_needs_1_to_28_days_and_a_start() {
        let (a, b) = homes();
        let long = Pattern::blocks([(&a, 20), (&b, 9)]).starting(date(2027, 1, 4));
        let none = Pattern::cycle(Vec::<Member>::new()).starting(date(2027, 1, 4));
        let unstarted = Pattern::week_on_week_off(&a, &b);

        for pattern in [long, none, unstarted] {
            assert!(matches!(pattern.check(), Err(Error::InvalidPattern { .. })));
        }
        assert!(
            Pattern::blocks([(&a, 14), (&b, 14)])
                .starting(date(2027, 1, 4))
                .check()
                .is_ok()
        );
    }

    #[test]
    fn it_is_stored_with_its_anchor_and_reads_back_the_same() {
        let (a, b) = homes();
        let pattern = Pattern::every_other_weekend(&a, &b)
            .starting(date(2027, 1, 7))
            .handover_at(time(17, 0, 0, 0))
            .handover_on(Weekday::Monday, time(8, 30, 0, 0));

        let json = serde_json::to_value(&pattern).unwrap();

        assert_eq!(
            json,
            serde_json::json!({
                "starts_on": "2027-01-07",
                "anchor_on": "2027-01-04",
                "members": [
                    { "member_type": "household", "member_id": "1" },
                    { "member_type": "household", "member_id": "2" },
                ],
                "days": [0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0],
                "handover_at": "17:00:00",
                "handover_on": { "monday": "08:30:00" },
            })
        );
        let read: Pattern = serde_json::from_value(json).unwrap();
        assert_eq!(
            run(&read, date(2027, 1, 7), 14),
            run(&pattern, date(2027, 1, 7), 14)
        );
        assert_eq!(read.handover_time(date(2027, 1, 11)), time(8, 30, 0, 0));
    }

    #[test]
    fn a_stored_pattern_with_a_stray_member_or_weekday_is_refused() {
        let stray = serde_json::json!({
            "starts_on": "2027-01-04", "anchor_on": "2027-01-04",
            "members": [], "days": [0], "handover_at": "00:00:00",
        });
        let weekday = serde_json::json!({
            "starts_on": "2027-01-04", "anchor_on": "2027-01-04",
            "members": [{ "member_type": "user", "member_id": "1" }], "days": [0],
            "handover_at": "00:00:00", "handover_on": { "someday": "08:00:00" },
        });

        assert!(serde_json::from_value::<Pattern>(stray).is_err());
        assert!(serde_json::from_value::<Pattern>(weekday).is_err());
    }
}
