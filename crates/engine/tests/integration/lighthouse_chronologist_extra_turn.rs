//! Runtime regression: Lighthouse Chronologist at LEVEL 7+ must take an extra
//! turn at the beginning of each opponent's end step.
//!
//! "At the beginning of each end step, if it's not your turn, take an extra
//! turn after this one." is printed inside the LEVEL 7+ striation, so the
//! trigger exists only while the leveler has 7+ level counters (CR 711.2b) and
//! its intervening-if clause is checked both when the end step begins and on
//! resolution (CR 603.4).

use engine::game::scenario::{GameRunner, GameScenario, P0, P1};
use engine::types::actions::GameAction;
use engine::types::counter::CounterType;
use engine::types::game_state::WaitingFor;
use engine::types::identifiers::ObjectId;
use engine::types::mana::{ManaType, ManaUnit};
use engine::types::phase::Phase;
use engine::types::zones::Zone;

use crate::support::shared_card_db;
use engine::game::scenario_db::GameScenarioDbExt;

const LIGHTHOUSE_CHRONOLOGIST: &str =
    "Level up {U} ({U}: Put a level counter on this. Level up only as a sorcery.)\n\
LEVEL 4-6\n\
2/4\n\
LEVEL 7+\n\
3/5\n\
At the beginning of each end step, if it's not your turn, take an extra turn after this one.";

fn pass_priority_until(runner: &mut GameRunner, stop: impl Fn(&GameRunner) -> bool) {
    for _ in 0..400 {
        if stop(runner) {
            return;
        }
        match &runner.state().waiting_for {
            WaitingFor::Priority { .. } => {
                runner.act(GameAction::PassPriority).expect("pass priority");
            }
            WaitingFor::DeclareAttackers { .. } => {
                runner.declare_attackers(&[]).expect("declare no attackers");
            }
            other => panic!("unexpected prompt while advancing: {other:?}"),
        }
    }
    panic!("stop condition never reached");
}

fn setup(levels: usize) -> (GameRunner, ObjectId, u32) {
    let mut scenario = GameScenario::new_n_player(2, 7);
    scenario.at_phase(Phase::PreCombatMain);
    scenario.with_library_top(P0, &["A1", "A2", "A3", "A4", "A5", "A6"]);
    scenario.with_library_top(P1, &["B1", "B2", "B3", "B4", "B5", "B6"]);
    let chronologist = scenario
        .add_creature_from_oracle(P0, "Lighthouse Chronologist", 1, 3, LIGHTHOUSE_CHRONOLOGIST)
        .id();
    let mut runner = scenario.build();

    // CR 702.87a: level up through the production activation path.
    for _ in 0..levels {
        let unit = ManaUnit::new(ManaType::Blue, ObjectId(0), false, vec![]);
        runner.state_mut().players[0].mana_pool.add(unit);
        runner.activate(chronologist, 0).resolve();
    }
    assert_eq!(
        runner.state().objects[&chronologist]
            .counters
            .get(&CounterType::Generic("level".to_string()))
            .copied()
            .unwrap_or(0),
        levels as u32,
        "precondition: level counters placed by level up"
    );
    let turn = runner.state().turn_number;
    (runner, chronologist, turn)
}

#[test]
fn level_seven_chronologist_takes_extra_turn_on_opponents_end_step() {
    let (mut runner, _chronologist, turn) = setup(7);
    assert_eq!(runner.state().active_player, P0);

    // P0's own end step: "if it's not your turn" is false → no extra turn.
    pass_priority_until(&mut runner, |r| r.state().turn_number == turn + 1);
    assert_eq!(runner.state().active_player, P1);
    assert!(
        runner.state().extra_turns.is_empty(),
        "no extra turn from the controller's own end step"
    );

    // P1's end step: trigger fires and resolves → P0 gets an extra turn.
    pass_priority_until(&mut runner, |r| r.state().turn_number == turn + 2);
    assert_eq!(runner.state().active_player, P0);
    pass_priority_until(&mut runner, |r| r.state().turn_number == turn + 3);
    assert_eq!(
        runner.state().active_player,
        P0,
        "P0 takes the extra turn granted at P1's end step, then its normal turn"
    );
}

#[test]
fn level_six_chronologist_takes_no_extra_turn() {
    let (mut runner, _chronologist, turn) = setup(6);
    pass_priority_until(&mut runner, |r| r.state().turn_number == turn + 2);
    assert_eq!(runner.state().active_player, P0);
    pass_priority_until(&mut runner, |r| r.state().turn_number == turn + 3);
    assert_eq!(
        runner.state().active_player,
        P1,
        "below LEVEL 7 → no extra turn"
    );
}

/// Same scenario on the shipped card data (the path real games use).
#[test]
fn real_card_level_seven_takes_extra_turn_on_opponents_end_step() {
    let db = shared_card_db().expect("integration fixture card db");
    let mut scenario = GameScenario::new_n_player(2, 7);
    scenario.at_phase(Phase::PreCombatMain);
    scenario.with_library_top(P0, &["A1", "A2", "A3", "A4", "A5", "A6"]);
    scenario.with_library_top(P1, &["B1", "B2", "B3", "B4", "B5", "B6"]);
    let chronologist = scenario.add_real_card(P0, "Lighthouse Chronologist", Zone::Battlefield, db);
    let mut runner = scenario.build();
    engine::game::rehydrate_game_from_card_db(runner.state_mut(), db);
    for _ in 0..7 {
        let unit = ManaUnit::new(ManaType::Blue, ObjectId(0), false, vec![]);
        runner.state_mut().players[0].mana_pool.add(unit);
        runner.activate(chronologist, 0).resolve();
    }
    assert_eq!(
        runner.state().objects[&chronologist]
            .counters
            .get(&CounterType::Generic("level".to_string()))
            .copied(),
        Some(7)
    );
    let turn = runner.state().turn_number;
    pass_priority_until(&mut runner, |r| r.state().turn_number == turn + 2);
    assert_eq!(runner.state().active_player, P0);
    pass_priority_until(&mut runner, |r| r.state().turn_number == turn + 3);
    assert_eq!(
        runner.state().active_player,
        P0,
        "extra turn from P1's end step"
    );
}
