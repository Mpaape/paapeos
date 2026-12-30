//! The second factor with a clock that stands still.

use super::*;
use crate::passwords::{Chosen, Passwords};
use paapeos_core::session::SessionKind;
use paapeos_store::MemoryStore;

const ANA: Holder<'static> = Holder {
    name: "ana",
    generation: 3,
};
/// The beginning of a step.
const NOW: u64 = 1_800_000_000;
/// A session, by its id.
const HERE: &str = "s1";

fn factors(store: &Arc<MemoryStore>) -> SecondFactors {
    SecondFactors::new(store.clone(), store.clone())
}

/// The code an app shows at `at` for the key it was given.
fn code_at(offer: &Offer, at: u64) -> String {
    let key = offer.key.replace(' ', "");
    let key = Secret::try_from_base32(key).unwrap();
    totp(key, "x").unwrap().generate(at).to_string()
}

/// Ana's second factor, turned on at [`NOW`].
async fn turned_on(factors: &SecondFactors, came_of: Option<&str>) -> (Offer, TurnedOn) {
    factors.begin(ANA, HERE, NOW, NOW).await.unwrap();
    let offer = factors.offer(ANA, HERE, "Ana", NOW).unwrap().unwrap();
    let code = code_at(&offer, NOW);
    let on = factors.turn_on(ANA, HERE, &code, came_of, NOW).await;
    (offer, on.unwrap())
}

async fn sign_in(store: &Arc<MemoryStore>) -> SignIn {
    let passwords = Passwords::new(store.clone(), store.clone());
    let chosen = Chosen::default();
    let password = passwords.set("ana", ANA, "a long walk home", chosen, NOW);
    SignIn {
        name: "ana".into(),
        generation: 3,
        password: password.await.unwrap(),
        typed: "Ana".into(),
        kind: SessionKind::Browser,
        device: "Firefox".into(),
        remember: true,
        next: "/media".into(),
    }
}

/// Appendix B of RFC 6238, whose codes have eight digits: ours are the last
/// six of them.
#[test]
fn the_codes_are_those_of_rfc_6238() {
    let key = || Secret::from(b"12345678901234567890".to_vec());
    for (at, code) in [
        (59, "94287082"),
        (1_111_111_109, "07081804"),
        (1_111_111_111, "14050471"),
        (1_234_567_890, "89005924"),
        (2_000_000_000, "69279037"),
        (20_000_000_000, "65353130"),
    ] {
        let made = totp(key(), "x").unwrap().generate(at).to_string();
        assert_eq!(made, code[2..], "at {at}");
    }
}

#[tokio::test]
async fn a_code_one_step_away_is_good_and_two_steps_late_is_not() {
    for (made_at, good) in [
        (NOW - 60, false),
        (NOW - 30, true),
        (NOW, true),
        (NOW + 30, true),
        (NOW + 60, false),
    ] {
        let store = Arc::<MemoryStore>::default();
        let factors = factors(&store);
        // Long before, so that no step was used yet.
        let (offer, _) = turned_on(&factors, None).await;
        let later = 3600;
        let code = code_at(&offer, made_at + later);
        let checked = factors.check(ANA, &code, NOW + later);
        let with = checked.await.unwrap();
        assert_eq!(with, good.then_some(With::App), "made at {made_at}");
    }
}

#[tokio::test]
async fn a_code_is_good_once_also_after_a_restart() {
    let store = Arc::<MemoryStore>::default();
    let first = factors(&store);
    let (offer, _) = turned_on(&first, None).await;
    // The one that turned it on opens nothing.
    let used = code_at(&offer, NOW);
    assert_eq!(first.check(ANA, &used, NOW).await.unwrap(), None);
    let later = NOW + 300;
    let code = code_at(&offer, later);
    assert!(first.check(ANA, &code, later).await.unwrap().is_some());
    let after = factors(&store);
    for factors in [&first, &after] {
        assert_eq!(factors.check(ANA, &code, later).await.unwrap(), None);
        // Nor does the one before it, which nobody used.
        let before = code_at(&offer, later - 30);
        assert_eq!(factors.check(ANA, &before, later).await.unwrap(), None);
    }
    let next = code_at(&offer, later + 30);
    assert!(after.check(ANA, &next, later).await.unwrap().is_some());
}

#[tokio::test]
async fn a_code_sent_twice_at_once_is_good_once() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    let (offer, on) = turned_on(&factors, None).await;
    let later = NOW + 300;
    for typed in [code_at(&offer, later), on.codes[0].clone()] {
        let both = tokio::join!(
            factors.check(ANA, &typed, later),
            factors.check(ANA, &typed, later)
        );
        let good = [both.0, both.1].map(|one| one.unwrap().is_some());
        assert_ne!(good[0], good[1]);
    }
}

#[tokio::test]
async fn a_recovery_code_is_good_once() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    let (_, on) = turned_on(&factors, None).await;
    assert_eq!(on.codes.len(), RECOVERY_CODES);
    let typed = on.codes[4].to_lowercase().replace('-', " ");
    let left = RECOVERY_CODES - 1;
    let with = factors.check(ANA, &typed, NOW).await.unwrap();
    assert_eq!(with, Some(With::Recovery { left }));
    assert_eq!(factors.check(ANA, &typed, NOW).await.unwrap(), None);
    let standing = factors.standing(ANA).await.unwrap().unwrap();
    assert_eq!((standing.since, standing.recovery_left), (NOW, left));
    for wrong in ["", "BCDF", "ABCD-EFGH", "12345", "1234567"] {
        assert_eq!(factors.check(ANA, wrong, NOW).await.unwrap(), None);
    }
    let events = AuditLog::recent(&*store, 10).await.unwrap();
    let used = events.iter().filter(|one| one.action == RECOVERY_ACTION);
    assert_eq!(used.count(), 1);
}

#[tokio::test]
async fn nothing_is_on_until_a_code_of_the_key_was_typed() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    let nothing = factors.turn_on(ANA, HERE, "000000", None, NOW).await;
    assert_eq!(nothing, Err(SecondFactorError::NotProved));
    factors.begin(ANA, HERE, NOW, NOW).await.unwrap();
    let offer = factors.offer(ANA, HERE, "Ana: x", NOW).unwrap().unwrap();
    assert!(offer.address.starts_with("otpauth://totp/paapeOS:Ana"));
    assert!(offer.address.contains("issuer=paapeOS"));
    let whole = offer.key.replace(' ', "");
    assert!(whole.len() == 32 && offer.address.contains(&whole));
    // Nobody else is shown it, nor this user in another session.
    let bo = Holder { name: "bo", ..ANA };
    let again = Holder {
        generation: 4,
        ..ANA
    };
    for (who, session) in [(bo, HERE), (again, HERE), (ANA, "s2")] {
        let shown = factors.offer(who, session, "x", NOW).unwrap();
        assert_eq!(shown, None);
    }
    let old = code_at(&offer, NOW - 300);
    let wrong = factors.turn_on(ANA, HERE, &old, None, NOW).await;
    assert_eq!(wrong, Err(SecondFactorError::Wrong));
    assert_eq!(factors.standing(ANA).await.unwrap(), None);
    assert!(store.keys(PREFIX).await.unwrap().is_empty());
    let good = code_at(&offer, NOW);
    let spaced = format!("{} {}", &good[..3], &good[3..]);
    factors
        .turn_on(ANA, HERE, &spaced, None, NOW)
        .await
        .unwrap();
    assert!(factors.standing(ANA).await.unwrap().is_some());
    // There is no second one over it.
    let begun = factors.begin(ANA, HERE, NOW, NOW).await;
    assert_eq!(begun, Err(SecondFactorError::AlreadyOn));
}

#[tokio::test]
async fn a_password_typed_six_minutes_ago_turns_nothing_on() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    factors.begin(ANA, HERE, NOW, NOW).await.unwrap();
    let offer = factors.offer(ANA, HERE, "Ana", NOW).unwrap().unwrap();
    let later = NOW + 360;
    assert_eq!(factors.offer(ANA, HERE, "Ana", later).unwrap(), None);
    let code = code_at(&offer, later);
    let late = factors.turn_on(ANA, HERE, &code, None, later).await;
    assert_eq!(late, Err(SecondFactorError::NotProved));
    // Typed again, the key is the one that is in the app by now.
    factors.begin(ANA, HERE, later, later).await.unwrap();
    let shown = factors.offer(ANA, HERE, "Ana", later).unwrap().unwrap();
    assert_eq!(shown, offer);
    let on = factors.turn_on(ANA, HERE, &code, None, later).await;
    assert!(on.is_ok());
}

/// What the password opens is counted from when it was typed, also when that
/// was to sign in, and not from when it is used.
#[tokio::test]
async fn a_password_typed_to_sign_in_counts_from_then() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    assert_eq!(factors.typed_at(ANA, HERE, NOW), None);
    factors.note_typed(ANA, HERE, NOW);
    let bo = Holder { name: "bo", ..ANA };
    let again = Holder {
        generation: 4,
        ..ANA
    };
    for (who, session) in [(bo, HERE), (again, HERE), (ANA, "s2")] {
        assert_eq!(factors.typed_at(who, session, NOW), None);
    }
    let last = NOW + PROVED_FOR - 1;
    let typed = factors.typed_at(ANA, HERE, last).unwrap();
    assert_eq!(typed, NOW);
    assert_eq!(factors.typed_at(ANA, HERE, last + 1), None);
    // Four minutes and more after the sign-in, one second is left.
    factors.begin(ANA, HERE, typed, last).await.unwrap();
    assert!(factors.offer(ANA, HERE, "Ana", last).unwrap().is_some());
    assert!(!factors.ran_late(ANA, HERE, last));
    assert_eq!(factors.offer(ANA, HERE, "Ana", last + 1).unwrap(), None);
    assert!(factors.ran_late(ANA, HERE, last + 1));
    assert!(!factors.ran_late(ANA, "s2", last + 1));
    let begun = factors.begin(ANA, HERE, typed, last + 1).await;
    assert_eq!(begun, Err(SecondFactorError::NotProved));
    // Signed out, and opened again with a button: nobody typed anything.
    factors.note_typed(ANA, HERE, last);
    factors.forget_proved(HERE);
    assert_eq!(factors.typed_at(ANA, HERE, last), None);
}

/// A browser that was signed out and opened again with its button is shown no
/// key on the password that was typed before: the one that waited is gone, in
/// that session alone, and its code turns nothing on.
#[tokio::test]
async fn a_session_opened_again_with_a_button_has_no_key_waiting() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    for session in [HERE, "s2"] {
        factors.note_typed(ANA, session, NOW);
        factors.begin(ANA, session, NOW, NOW).await.unwrap();
    }
    let shown = factors.offer(ANA, HERE, "Ana", NOW).unwrap().unwrap();
    let code = code_at(&shown, NOW);
    factors.forget_proved(HERE);
    assert_eq!(factors.typed_at(ANA, HERE, NOW + 1), None);
    assert_eq!(factors.offer(ANA, HERE, "Ana", NOW + 1).unwrap(), None);
    assert!(!factors.ran_late(ANA, HERE, NOW + PROVED_FOR));
    let on = factors.turn_on(ANA, HERE, &code, None, NOW + 1).await;
    assert_eq!(on.err(), Some(SecondFactorError::NotProved));
    assert_eq!(factors.standing(ANA).await.unwrap(), None);
    // The other session of hers typed its own.
    assert!(factors.offer(ANA, "s2", "Ana", NOW + 1).unwrap().is_some());
}

#[tokio::test]
async fn a_user_answers_the_offer_once_and_somebody_else_of_that_name_too() {
    let store = Arc::<MemoryStore>::default();
    let first = factors(&store);
    assert!(!first.was_offered(ANA).await.unwrap());
    first.answered_offer(ANA, NOW).await.unwrap();
    for factors in [&first, &factors(&store)] {
        assert!(factors.was_offered(ANA).await.unwrap());
        let again = Holder {
            generation: 4,
            ..ANA
        };
        assert!(!factors.was_offered(again).await.unwrap());
    }
    // It is no second factor.
    assert!(store.keys(PREFIX).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_key_that_was_never_used_is_another_after_half_an_hour() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    factors.begin(ANA, HERE, NOW, NOW).await.unwrap();
    let first = factors.offer(ANA, HERE, "Ana", NOW).unwrap();
    let later = NOW + KEY_FOR;
    factors.begin(ANA, HERE, later, later).await.unwrap();
    assert_ne!(factors.offer(ANA, HERE, "Ana", later).unwrap(), first);
}

#[tokio::test]
async fn another_user_of_a_freed_name_does_not_inherit_it() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    let (offer, on) = turned_on(&factors, None).await;
    let another = Holder {
        generation: 4,
        ..ANA
    };
    assert_eq!(factors.standing(another).await.unwrap(), None);
    let later = NOW + 300;
    for typed in [&code_at(&offer, later), &on.codes[0]] {
        let checked = factors.check(another, typed, later).await.unwrap();
        assert_eq!(checked, None);
    }
    // Theirs takes its place.
    factors.begin(another, HERE, NOW, NOW).await.unwrap();
    let offer = factors.offer(another, HERE, "Ana", NOW).unwrap().unwrap();
    let code = code_at(&offer, NOW);
    let theirs = factors.turn_on(another, HERE, &code, None, NOW).await;
    assert!(theirs.is_ok());
    assert_eq!(factors.standing(ANA).await.unwrap(), None);
}

#[tokio::test]
async fn what_came_of_an_approval_is_taken_back_and_nothing_else() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    turned_on(&factors, Some("a1")).await;
    let take = |approval| factors.take_back("ops", "ana", approval, NOW);
    assert_eq!(take("a2").await.unwrap(), (false, Ok(())));
    assert!(factors.standing(ANA).await.unwrap().is_some());
    assert_eq!(take("a1").await.unwrap(), (true, Ok(())));
    assert_eq!(factors.standing(ANA).await.unwrap(), None);
    assert_eq!(take("a1").await.unwrap(), (false, Ok(())), "once");
    turned_on(&factors, None).await;
    assert_eq!(take("a1").await.unwrap(), (false, Ok(())));
    let events = AuditLog::recent(&*store, 10).await.unwrap();
    assert!(events
        .iter()
        .any(|event| event.action == TAKEN_BACK_ACTION && event.actor == "ops"));
}

#[tokio::test]
async fn one_that_is_withdrawn_is_the_one_that_was_turned_on() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    let (_, first) = turned_on(&factors, None).await;
    assert!(factors.turn_off("ana", ANA, NOW).await.unwrap());
    let (_, second) = turned_on(&factors, None).await;
    factors.withdraw("ana", &first, NOW).await.unwrap();
    assert!(factors.standing(ANA).await.unwrap().is_some());
    factors.withdraw("ana", &second, NOW).await.unwrap();
    assert_eq!(factors.standing(ANA).await.unwrap(), None);
}

/// A store that holds what nobody can read says nothing of who has one:
/// nobody is let in without it, and the server's command turns it off.
#[tokio::test]
async fn what_cannot_be_read_lets_nobody_in() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    let key = format!("{PREFIX}ana");
    store
        .put(&key, b"{\"key\":\"SECRET".to_vec())
        .await
        .unwrap();
    let error = factors.standing(ANA).await.unwrap_err();
    assert!(matches!(&error, SecondFactorError::Unavailable(why) if !why.contains("SECRET")));
    assert!(factors.check(ANA, "123456", NOW).await.is_err());
    assert!(factors.turn_off("server", ANA, NOW).await.unwrap());
    assert_eq!(factors.standing(ANA).await.unwrap(), None);
    assert!(!factors.turn_off("server", ANA, NOW).await.unwrap());
}

#[tokio::test]
async fn neither_the_key_nor_a_code_is_written_where_people_read() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    let (offer, on) = turned_on(&factors, None).await;
    factors.check(ANA, &on.codes[0], NOW).await.unwrap();
    factors.turn_off("ana", ANA, NOW).await.unwrap();
    let events = AuditLog::recent(&*store, 10).await.unwrap();
    assert_eq!(events.len(), 3);
    let said = format!("{events:?} {offer:?} {on:?}");
    let bare = offer.key.replace(' ', "");
    for secret in on.codes.iter().chain([&offer.key, &bare]) {
        assert!(!said.contains(secret.as_str()), "{said}");
    }
    // What is kept has the key, and the recovery codes as hashes alone.
    turned_on(&factors, None).await;
    let kept = store.get("second-factor/ana").await.unwrap().unwrap();
    let kept = String::from_utf8(kept).unwrap();
    for code in &on.codes {
        assert!(!kept.contains(code.as_str()) && !kept.contains(&code.replace('-', "")));
    }
}

#[tokio::test]
async fn five_wrong_codes_end_a_sign_in() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    let (offer, _) = turned_on(&factors, None).await;
    let waits = sign_in(&store).await;
    let ticket = factors.wait(waits.clone(), NOW).unwrap();
    let browser = SessionKind::Browser;
    let answer = |typed: String, at| {
        let (factors, ticket) = (&factors, ticket.as_str());
        async move { factors.answer(ticket, browser, &typed, at).await.unwrap() }
    };
    let later = NOW + 60;
    for _ in 1..SIGN_IN_TRIES {
        let wrong = answer("BCDF-GHJK".into(), later).await;
        assert_eq!(wrong, Answer::Wrong(Box::new(waits.clone())));
    }
    let over = Answer::Over(Some(Box::new(waits.clone())));
    assert_eq!(answer("BCDF-GHJK".into(), later).await, over);
    // Not even the right one, and it is not spent.
    let right = code_at(&offer, later);
    assert_eq!(answer(right.clone(), later).await, over);
    let known = factors.waiting(&ticket, browser, later).unwrap();
    assert_eq!(known, (waits.clone(), false));
    assert!(factors.check(ANA, &right, later).await.unwrap().is_some());
}

#[tokio::test]
async fn a_sign_in_waits_five_minutes_for_its_own_kind_and_opens_once() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    let (offer, _) = turned_on(&factors, None).await;
    let waits = sign_in(&store).await;
    let browser = SessionKind::Browser;
    let ticket = factors.wait(waits.clone(), NOW).unwrap();
    let late = NOW + SIGN_IN_FOR;
    let code = code_at(&offer, late);
    let answer = factors.answer(&ticket, browser, &code, late).await.unwrap();
    assert_eq!(answer, Answer::Over(Some(Box::new(waits.clone()))));
    // A ticket of a browser is nothing to a program, nor is another text.
    let soon = NOW + 90;
    let code = code_at(&offer, soon);
    let device = SessionKind::Device;
    for (ticket, kind) in [(ticket.as_str(), device), ("x", browser)] {
        assert!(factors.waiting(ticket, kind, soon).is_none());
        let answer = factors.answer(ticket, kind, &code, soon).await.unwrap();
        assert_eq!(answer, Answer::Over(None));
    }
    let answer = factors.answer(&ticket, browser, &code, soon).await.unwrap();
    assert_eq!(answer, Answer::Right(Box::new(waits), With::App));
    let again = factors.answer(&ticket, browser, &code, soon).await.unwrap();
    assert_eq!(again, Answer::Over(None));
}

/// Turned off on the server while somebody stands before the page that asks
/// for a code: the page does not go on refusing them.
#[tokio::test]
async fn a_sign_in_is_over_once_the_second_factor_is_off() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    turned_on(&factors, None).await;
    let waits = sign_in(&store).await;
    let browser = SessionKind::Browser;
    let ticket = factors.wait(waits.clone(), NOW).unwrap();
    factors.turn_off("server", ANA, NOW).await.unwrap();
    let answer = factors.answer(&ticket, browser, "123456", NOW).await;
    assert_eq!(answer.unwrap(), Answer::Over(Some(Box::new(waits))));
}

#[tokio::test]
async fn one_user_does_not_take_the_place_of_everybody_who_waits() {
    let store = Arc::<MemoryStore>::default();
    let factors = factors(&store);
    let ana = sign_in(&store).await;
    let bo = SignIn {
        name: "bo".into(),
        ..ana.clone()
    };
    let theirs = factors.wait(bo, NOW).unwrap();
    let first = factors.wait(ana.clone(), NOW).unwrap();
    for _ in 0..300 {
        factors.wait(ana.clone(), NOW).unwrap();
    }
    let browser = SessionKind::Browser;
    assert!(factors.waiting(&theirs, browser, NOW).is_some());
    assert!(factors.waiting(&first, browser, NOW).is_none());
}
