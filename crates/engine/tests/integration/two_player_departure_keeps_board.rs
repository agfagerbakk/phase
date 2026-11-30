//! CR 104.1 + CR 104.2a + CR 104.5 + CR 800.1 + CR 800.4: a departure from a
//! game that began with two players ends it, and nothing moves. The departure
//! procedure of CR 800.4a lives in the optional multiplayer rules (CR 800.1 —
//! "a game that begins with more than two players"); in a two-player game the
//! departure crowns the opponent (CR 104.2a) and the game ends immediately
//! (CR 104.1), so the loser's board is still there for the post-game review
//! (issue #11477).
//!
//! Multiplayer games keep CR 800.4a at every departure, including the one that
//! ends the game (CR 405.6h), and a two-player Planechase game keeps CR 901.10
//! (CR 901.2: Planechase may be a two-player game): the leaver's owned objects
//! leave, and so do the stack objects it controls that are not represented by
//! a card — its abilities and its spell copies (CR 109.1 + CR 707.10 +
//! CR 113.8) — except abilities from phenomena (CR 901.10b).

use engine::database::card_db::CardDatabase;
use engine::game::deck_loading::create_planar_deck_card;
use engine::game::match_flow::game_on_board;
use engine::game::planechase::{planar_ability_sentinel_id, restamp_planar_objects_to_controller};
use engine::game::scenario::{GameRunner, GameScenario, P0, P1};
use engine::game::scenario_db::GameScenarioDbExt;
use engine::types::ability::{Effect, ResolvedAbility, TargetRef};
use engine::types::actions::GameAction;
use engine::types::events::GameEvent;
use engine::types::format::{ChallengeDeck, FormatConfig};
use engine::types::game_state::{
    CastPaymentMode, StackEntry, StackEntryKind, StackObjectClass, WaitingFor,
};
use engine::types::identifiers::ObjectId;
use engine::types::mana::{ManaType, ManaUnit};
use engine::types::match_config::{MatchConfig, MatchPhase, MatchType};
use engine::types::phase::Phase;
use engine::types::player::PlayerId;
use engine::types::zones::Zone;

use crate::support::shared_card_db;

const P2: PlayerId = PlayerId(2);

const GRIZZLY_BEARS: &str = "Grizzly Bears";
const ISLAND: &str = "Island";
const ISLAND_TEXT: &str = "({T}: Add {U}.)";
const LIGHTNING_BOLT: &str = "Lightning Bolt";
const LIGHTNING_BOLT_TEXT: &str = "Lightning Bolt deals 3 damage to any target.";
const FLAME_RIFT: &str = "Flame Rift";
const FLAME_RIFT_TEXT: &str = "Flame Rift deals 4 damage to each player.";
const DOOR_TO_NOTHINGNESS: &str = "Door to Nothingness";
const DOOR_TO_NOTHINGNESS_TEXT: &str = "This artifact enters tapped.\n{W}{W}{U}{U}{B}{B}{R}{R}{G}{G}, {T}, Sacrifice this artifact: Target player loses the game.";
const ACT_OF_TREASON: &str = "Act of Treason";
const ACT_OF_TREASON_TEXT: &str = "Gain control of target creature until end of turn. Untap that creature. It gains haste until end of turn. (It can attack and {T} this turn.)";
const MUTUAL_EPIPHANY: &str = "Mutual Epiphany";
const MUTUAL_EPIPHANY_TEXT: &str = "When you encounter Mutual Epiphany, each player draws four cards. (Then planeswalk away from this phenomenon.)";
const TWINCAST: &str = "Twincast";
const TWINCAST_TEXT: &str =
    "Copy target instant or sorcery spell. You may choose new targets for the copy.";
const COMMANDEER: &str = "Commandeer";
const COMMANDEER_TEXT: &str = "You may exile two blue cards from your hand rather than pay this spell's mana cost.\nGain control of target noncreature spell. You may choose new targets for it. (If that spell is an artifact, enchantment, or planeswalker, the permanent enters under your control.)";

/// The card fixture, with `name` checked against its verbatim Oracle text.
fn db_with(cards: &[(&str, &str)]) -> &'static CardDatabase {
    let db = shared_card_db().expect("integration card fixture must load");
    for (name, text) in cards {
        assert_eq!(
            db.get_face_by_name(name)
                .unwrap_or_else(|| panic!("{name} is in the card fixture"))
                .oracle_text
                .as_deref(),
            Some(*text),
            "{name} is loaded with its verbatim Oracle text"
        );
    }
    db
}

fn pool(mana: &[ManaType]) -> Vec<ManaUnit> {
    mana.iter()
        .map(|&color| ManaUnit::new(color, ObjectId(0), false, vec![]))
        .collect()
}

/// The shared board: a game of `seats` seats in `format`, at P0's precombat
/// main phase with P0's priority. Every seat has Grizzly Bears (no rules text)
/// on the battlefield and an Island in its library. `configure` adds what a row
/// needs. Returns the runner and each seat's Bears and Island, by seat.
struct Board {
    runner: GameRunner,
    bears: Vec<ObjectId>,
    islands: Vec<ObjectId>,
}

fn board(
    format: FormatConfig,
    seats: u8,
    configure: impl FnOnce(&mut GameScenario, &'static CardDatabase),
) -> Board {
    let db = db_with(&[(ISLAND, ISLAND_TEXT)]);
    let mut scenario = GameScenario::new_with_format(format, seats, 42);
    scenario.at_phase(Phase::PreCombatMain);
    let mut bears = Vec::new();
    let mut islands = Vec::new();
    for seat in 0..seats {
        let player = PlayerId(seat);
        bears.push(scenario.add_real_card(player, GRIZZLY_BEARS, Zone::Battlefield, db));
        islands.push(scenario.add_real_card(player, ISLAND, Zone::Library, db));
    }
    configure(&mut scenario, db);
    Board {
        runner: scenario.build(),
        bears,
        islands,
    }
}

fn two_player_board(configure: impl FnOnce(&mut GameScenario, &'static CardDatabase)) -> Board {
    board(FormatConfig::standard(), 2, configure)
}

fn concede(runner: &mut GameRunner, player: PlayerId) -> Vec<GameEvent> {
    runner
        .act(GameAction::Concede { player_id: player })
        .expect("a concession is accepted")
        .events
}

fn zone(runner: &GameRunner, id: ObjectId) -> Zone {
    runner.state().objects[&id].zone
}

fn controller(runner: &GameRunner, id: ObjectId) -> PlayerId {
    runner.state().objects[&id].controller
}

fn assert_game_over(runner: &GameRunner, winner: Option<PlayerId>) {
    assert_eq!(
        runner.state().waiting_for,
        WaitingFor::GameOver { winner },
        "the departure ends the game"
    );
}

fn has_event(events: &[GameEvent], pred: impl Fn(&GameEvent) -> bool) -> bool {
    events.iter().any(pred)
}

fn pass(runner: &mut GameRunner) {
    runner
        .act(GameAction::PassPriority)
        .expect("passing priority is accepted");
}

/// CR 602.2: announce Door to Nothingness's ability targeting `target` and pay
/// its costs, stopping with the ability on the stack and its controller holding
/// priority.
fn activate_door(runner: &mut GameRunner, door: ObjectId, target: PlayerId) {
    runner
        .act(GameAction::ActivateAbility {
            source_id: door,
            ability_index: 0,
            payment_mode: CastPaymentMode::Auto,
        })
        .expect("Door to Nothingness's ability can be activated");
    for _ in 0..16 {
        match &runner.state().waiting_for {
            WaitingFor::TargetSelection { .. } => {
                runner
                    .act(GameAction::ChooseTarget {
                        target: Some(TargetRef::Player(target)),
                    })
                    .expect("the target player is legal");
            }
            WaitingFor::ManaPayment { .. } => pass(runner),
            WaitingFor::Priority { .. } => return,
            other => panic!("unexpected prompt while activating Door to Nothingness: {other:?}"),
        }
    }
    panic!("Door to Nothingness's activation did not reach priority");
}

/// CR 601.2: cast `spell` (already in its controller's hand, mana in pool)
/// targeting the spell `target` on the stack, stopping with it on the stack.
fn cast_at_spell(runner: &mut GameRunner, spell: ObjectId, target: ObjectId) {
    let card_id = runner.state().objects[&spell].card_id;
    runner
        .act(GameAction::CastSpell {
            object_id: spell,
            card_id,
            targets: vec![],
            payment_mode: CastPaymentMode::Auto,
        })
        .expect("the spell can be cast");
    for _ in 0..16 {
        match &runner.state().waiting_for {
            WaitingFor::TargetSelection { .. } => {
                runner
                    .act(GameAction::ChooseTarget {
                        target: Some(TargetRef::Object(target)),
                    })
                    .expect("the target spell is legal");
            }
            WaitingFor::ManaPayment { .. } => pass(runner),
            WaitingFor::Priority { .. } => return,
            other => panic!("unexpected cast prompt: {other:?}"),
        }
    }
    panic!("the cast did not reach priority");
}

/// Both players pass until `spell` has resolved into its owner's graveyard,
/// keeping the targets at "You may choose new targets for …" (the loop of
/// `cascade_spell_ability_spells::stolen_cascade_spell_still_cascades_for_its_caster`).
fn resolve_keeping_targets(runner: &mut GameRunner, spell: ObjectId) {
    for _ in 0..16 {
        if zone(runner, spell) == Zone::Graveyard
            && matches!(runner.state().waiting_for, WaitingFor::Priority { .. })
        {
            return;
        }
        match &runner.state().waiting_for {
            WaitingFor::Priority { .. } => pass(runner),
            WaitingFor::OptionalEffectChoice { .. } => {
                runner
                    .act(GameAction::DecideOptionalEffect { accept: false })
                    .expect("keep the targets");
            }
            WaitingFor::CopyRetarget { .. } => {
                runner
                    .act(GameAction::KeepAllCopyTargets)
                    .expect("keep the targets");
            }
            other => panic!("unexpected prompt while the spell resolves: {other:?}"),
        }
    }
    panic!("the spell did not resolve");
}

/// R1 — CR 104.3a + CR 104.2a + CR 104.1: a two-player concession ends the
/// game and moves nothing. Neither CR 800.4a's owned-object step (the loser's
/// Bears stay on the battlefield, its resolved Act of Treason stays in its
/// graveyard) nor its control step (P0 still controls the Bears it stole) runs.
///
/// Act of Treason: "Gain control of target creature until end of turn. Untap
/// that creature. It gains haste until end of turn. (It can attack and {T} this
/// turn.)"
#[test]
fn two_player_concession_keeps_the_board() {
    let db = db_with(&[(ACT_OF_TREASON, ACT_OF_TREASON_TEXT)]);
    let mut aot = None;
    let Board {
        mut runner, bears, ..
    } = two_player_board(|scenario, _| {
        aot = Some(scenario.add_real_card(P0, ACT_OF_TREASON, Zone::Hand, db));
        scenario.with_mana_pool(
            P0,
            pool(&[ManaType::Red, ManaType::Colorless, ManaType::Colorless]),
        );
    });
    let aot = aot.expect("Act of Treason added");
    let (p0_bears, p1_bears) = (bears[0], bears[1]);
    runner.cast(aot).target_object(p1_bears).resolve();
    // Reach guard: the steal landed (owner P1 ≠ controller P0).
    assert_eq!(controller(&runner, p1_bears), P0);
    assert_eq!(zone(&runner, aot), Zone::Graveyard);

    let events = concede(&mut runner, P0);

    assert_game_over(&runner, Some(P1));
    assert!(has_event(&events, |e| matches!(
        e,
        GameEvent::PlayerEliminated { player_id } if *player_id == P0
    )));
    assert!(has_event(&events, |e| matches!(
        e,
        GameEvent::GameOver { winner: Some(winner) } if *winner == P1
    )));
    assert_eq!(zone(&runner, p0_bears), Zone::Battlefield);
    assert_eq!(controller(&runner, p0_bears), P0);
    assert_eq!(zone(&runner, aot), Zone::Graveyard);
    assert_eq!(zone(&runner, p1_bears), Zone::Battlefield);
    assert_eq!(
        controller(&runner, p1_bears),
        P0,
        "CR 104.1: no control effect ends when a two-player game ends"
    );
}

/// R2 — CR 704.5a + CR 104.2a + CR 104.1: a loss to the life state-based action
/// ends the two-player game with the loser's battlefield and library intact.
///
/// Lightning Bolt: "Lightning Bolt deals 3 damage to any target."
#[test]
fn two_player_life_loss_keeps_the_board() {
    let db = db_with(&[(LIGHTNING_BOLT, LIGHTNING_BOLT_TEXT)]);
    let mut bolt = None;
    let Board {
        mut runner,
        bears,
        islands,
    } = two_player_board(|scenario, _| {
        scenario.with_life(P1, 3);
        bolt = Some(scenario.add_real_card(P0, LIGHTNING_BOLT, Zone::Hand, db));
        scenario.with_mana_pool(P0, pool(&[ManaType::Red]));
    });
    let bolt = bolt.expect("Lightning Bolt added");

    let outcome = runner.cast(bolt).target_player(P1).resolve();

    assert!(has_event(outcome.events(), |e| matches!(
        e,
        GameEvent::PlayerLost { player_id, .. } if *player_id == P1
    )));
    assert_game_over(&runner, Some(P0));
    assert!(runner.state().players[1].life <= 0);
    assert_eq!(zone(&runner, bears[1]), Zone::Battlefield);
    assert_eq!(zone(&runner, islands[1]), Zone::Library);
}

/// R3 — CR 104.3e + CR 104.2a + CR 104.1: a player who loses the game to an
/// effect leaves the two-player game with its board intact.
///
/// Door to Nothingness: "This artifact enters tapped.\n{W}{W}{U}{U}{B}{B}{R}{R}
/// {G}{G}, {T}, Sacrifice this artifact: Target player loses the game."
#[test]
fn two_player_effect_loss_keeps_the_board() {
    let db = db_with(&[(DOOR_TO_NOTHINGNESS, DOOR_TO_NOTHINGNESS_TEXT)]);
    let mut door = None;
    let Board {
        mut runner, bears, ..
    } = two_player_board(|scenario, _| {
        door = Some(scenario.add_real_card(P0, DOOR_TO_NOTHINGNESS, Zone::Battlefield, db));
        scenario.with_mana_pool(P0, door_mana());
    });
    let door = door.expect("Door to Nothingness added");
    runner.state_mut().objects.get_mut(&door).unwrap().tapped = false;

    activate_door(&mut runner, door, P1);
    let mut events = Vec::new();
    while matches!(runner.state().waiting_for, WaitingFor::Priority { .. })
        && !runner.state().stack.is_empty()
    {
        events.extend(
            runner
                .act(GameAction::PassPriority)
                .expect("passing priority is accepted")
                .events,
        );
    }

    assert!(has_event(&events, |e| matches!(
        e,
        GameEvent::PlayerLost { player_id, .. } if *player_id == P1
    )));
    assert_game_over(&runner, Some(P0));
    assert_eq!(zone(&runner, bears[1]), Zone::Battlefield);
    assert_eq!(zone(&runner, door), Zone::Graveyard);
    assert_eq!(runner.state().objects[&door].owner, P0);
}

fn door_mana() -> Vec<ManaUnit> {
    pool(&[
        ManaType::White,
        ManaType::White,
        ManaType::Blue,
        ManaType::Blue,
        ManaType::Black,
        ManaType::Black,
        ManaType::Red,
        ManaType::Red,
        ManaType::Green,
        ManaType::Green,
    ])
}

/// R4 — CR 104.4a + CR 104.1: when both players of a two-player game lose
/// simultaneously the game is a draw, and both boards stay.
///
/// Flame Rift: "Flame Rift deals 4 damage to each player."
#[test]
fn two_player_simultaneous_loss_draws_and_keeps_both_boards() {
    let db = db_with(&[(FLAME_RIFT, FLAME_RIFT_TEXT)]);
    let mut rift = None;
    let Board {
        mut runner, bears, ..
    } = two_player_board(|scenario, _| {
        scenario.with_life(P0, 4);
        scenario.with_life(P1, 4);
        rift = Some(scenario.add_real_card(P0, FLAME_RIFT, Zone::Hand, db));
        scenario.with_mana_pool(P0, pool(&[ManaType::Red, ManaType::Colorless]));
    });
    let rift = rift.expect("Flame Rift added");

    runner.cast(rift).resolve();

    assert_game_over(&runner, None);
    assert_eq!(zone(&runner, bears[0]), Zone::Battlefield);
    assert_eq!(zone(&runner, bears[1]), Zone::Battlefield);
    assert_eq!(zone(&runner, rift), Zone::Graveyard);
}

/// R5 — CR 800.1 + CR 800.4a: in a multiplayer game that goes on, the leaver's
/// owned objects leave the game (preservation).
#[test]
fn three_player_departure_still_exiles_the_leavers_objects() {
    let Board {
        mut runner, bears, ..
    } = board(FormatConfig::standard(), 3, |_, _| {});

    concede(&mut runner, P1);

    assert!(
        matches!(runner.state().waiting_for, WaitingFor::Priority { .. }),
        "CR 800.4: the multiplayer game goes on, got {:?}",
        runner.state().waiting_for
    );
    assert_eq!(zone(&runner, bears[1]), Zone::Exile);
    assert_eq!(zone(&runner, bears[0]), Zone::Battlefield);
}

/// R6 — CR 800.1 + CR 405.6h + CR 800.4a: the procedure is decided by how many
/// players the game began with. The departure that ends a three-player game
/// still sweeps the leaver, though only two players remained before it.
#[test]
fn three_player_game_ending_departure_still_exiles_the_leavers_objects() {
    let Board {
        mut runner, bears, ..
    } = board(FormatConfig::standard(), 3, |_, _| {});

    concede(&mut runner, P1);
    assert!(matches!(
        runner.state().waiting_for,
        WaitingFor::Priority { .. }
    ));
    concede(&mut runner, P2);

    assert_game_over(&runner, Some(P0));
    assert_eq!(zone(&runner, bears[1]), Zone::Exile);
    assert_eq!(zone(&runner, bears[2]), Zone::Exile);
    assert_eq!(zone(&runner, bears[0]), Zone::Battlefield);
}

/// R7 — CR 800.1 + CR 810.8a + CR 800.4a: a Two-Headed Giant game began with
/// four players, so the team that leaves (ending the game) is still swept,
/// though only two teams played.
#[test]
fn two_headed_giant_team_departure_still_exiles_the_leavers_objects() {
    let Board {
        mut runner, bears, ..
    } = board(FormatConfig::two_headed_giant(), 4, |_, _| {});

    concede(&mut runner, P2);

    assert!(runner.state().players[2].is_eliminated);
    assert!(runner.state().players[3].is_eliminated);
    assert_game_over(&runner, Some(P0));
    assert_eq!(zone(&runner, bears[2]), Zone::Exile);
    assert_eq!(zone(&runner, bears[3]), Zone::Exile);
    assert_eq!(zone(&runner, bears[0]), Zone::Battlefield);
    assert_eq!(zone(&runner, bears[1]), Zone::Battlefield);
}

/// R8 — CR 104.1: CR 800.4a's third step does not run in a two-player game, so
/// the leaver's ability stays on the finished game's stack, and its sacrificed
/// Door stays in its graveyard.
///
/// Door to Nothingness: "This artifact enters tapped.\n{W}{W}{U}{U}{B}{B}{R}{R}
/// {G}{G}, {T}, Sacrifice this artifact: Target player loses the game."
#[test]
fn two_player_concession_leaves_the_leavers_ability_on_the_stack() {
    let db = db_with(&[(DOOR_TO_NOTHINGNESS, DOOR_TO_NOTHINGNESS_TEXT)]);
    let mut door = None;
    let Board { mut runner, .. } = two_player_board(|scenario, _| {
        door = Some(scenario.add_real_card(P0, DOOR_TO_NOTHINGNESS, Zone::Battlefield, db));
        scenario.with_mana_pool(P0, door_mana());
    });
    let door = door.expect("Door to Nothingness added");
    runner.state_mut().objects.get_mut(&door).unwrap().tapped = false;

    activate_door(&mut runner, door, P1);
    assert_eq!(
        runner.state().stack.len(),
        1,
        "reach guard: the ability is on the stack"
    );
    let activation = runner.state().stack[0].id;

    concede(&mut runner, P0);

    assert_game_over(&runner, Some(P1));
    assert_eq!(runner.state().stack.len(), 1);
    let entry = &runner.state().stack[0];
    assert_eq!(entry.id, activation);
    assert_eq!(entry.controller, P0);
    assert_eq!(zone(&runner, door), Zone::Graveyard);
}

/// R9 — CR 104.1: a two-player concession during the leaver's own announced
/// cast retires the cast's scaffolding, and the card is not moved.
///
/// Lightning Bolt: "Lightning Bolt deals 3 damage to any target."
#[test]
fn two_player_concession_mid_cast_retires_the_cast_and_moves_nothing() {
    let db = db_with(&[(LIGHTNING_BOLT, LIGHTNING_BOLT_TEXT)]);
    let mut bolt = None;
    let Board { mut runner, .. } = two_player_board(|scenario, _| {
        bolt = Some(scenario.add_real_card(P0, LIGHTNING_BOLT, Zone::Hand, db));
        scenario.with_mana_pool(P0, pool(&[ManaType::Red]));
    });
    let bolt = bolt.expect("Lightning Bolt added");
    let card_id = runner.state().objects[&bolt].card_id;
    runner
        .act(GameAction::CastSpell {
            object_id: bolt,
            card_id,
            targets: vec![],
            payment_mode: CastPaymentMode::Auto,
        })
        .expect("Lightning Bolt is announced");
    assert!(
        runner.state().waiting_for.has_pending_cast(),
        "reach guard: the cast is announced and waits for its target, got {:?}",
        runner.state().waiting_for
    );
    let zone_before = zone(&runner, bolt);
    assert_ne!(zone_before, Zone::Exile);

    concede(&mut runner, P0);

    assert_game_over(&runner, Some(P1));
    assert!(runner.state().pending_cast.is_none());
    assert_eq!(zone(&runner, bolt), zone_before);
}

/// R10 — CR 901.2 + CR 901.10: in a two-player Planechase game the leaver's
/// owned objects leave the game, but no Planechase rule ends its control
/// effects (CR 800.4a's second step), so P0 still controls the Bears it stole.
///
/// Act of Treason: "Gain control of target creature until end of turn. Untap
/// that creature. It gains haste until end of turn. (It can attack and {T} this
/// turn.)"
#[test]
fn two_player_planechase_concession_exiles_owned_objects_but_keeps_control() {
    let db = db_with(&[(ACT_OF_TREASON, ACT_OF_TREASON_TEXT)]);
    let mut aot = None;
    let Board {
        mut runner, bears, ..
    } = board(FormatConfig::planechase(), 2, |scenario, _| {
        aot = Some(scenario.add_real_card(P0, ACT_OF_TREASON, Zone::Hand, db));
        scenario.with_mana_pool(
            P0,
            pool(&[ManaType::Red, ManaType::Colorless, ManaType::Colorless]),
        );
    });
    let aot = aot.expect("Act of Treason added");
    let (p0_bears, p1_bears) = (bears[0], bears[1]);
    runner.cast(aot).target_object(p1_bears).resolve();
    assert_eq!(
        controller(&runner, p1_bears),
        P0,
        "reach guard: the steal landed"
    );

    concede(&mut runner, P0);

    assert_game_over(&runner, Some(P1));
    assert_eq!(
        zone(&runner, p0_bears),
        Zone::Exile,
        "CR 901.10: owned objects leave"
    );
    assert_eq!(
        zone(&runner, aot),
        Zone::Exile,
        "CR 901.10: owned objects leave"
    );
    assert_eq!(zone(&runner, p1_bears), Zone::Battlefield);
    assert_eq!(
        controller(&runner, p1_bears),
        P0,
        "no Planechase rule ends the leaver's control effects"
    );
}

/// The Planechase boards of R10b–R10e: P0 with Grizzly Bears, the `p0_card`
/// card in its zone (untapped if on the battlefield) and `p0_mana` in pool; P1
/// with Lightning Bolt in hand and {R} in pool.
struct PlanechaseStackBoard {
    runner: GameRunner,
    p0_bears: ObjectId,
    p0_card: ObjectId,
    bolt: ObjectId,
}

fn planechase_stack_board(
    p0_card: (&str, &str, Zone),
    p0_mana: Vec<ManaUnit>,
) -> PlanechaseStackBoard {
    let (name, text, card_zone) = p0_card;
    let db = db_with(&[(name, text), (LIGHTNING_BOLT, LIGHTNING_BOLT_TEXT)]);
    let mut ids = None;
    let Board {
        mut runner, bears, ..
    } = board(FormatConfig::planechase(), 2, |scenario, _| {
        let card = scenario.add_real_card(P0, name, card_zone, db);
        let bolt = scenario.add_real_card(P1, LIGHTNING_BOLT, Zone::Hand, db);
        scenario.with_mana_pool(P0, p0_mana);
        scenario.with_mana_pool(P1, pool(&[ManaType::Red]));
        ids = Some((card, bolt));
    });
    let (p0_card, bolt) = ids.expect("cards added");
    if card_zone == Zone::Battlefield {
        runner.state_mut().objects.get_mut(&p0_card).unwrap().tapped = false;
    }
    PlanechaseStackBoard {
        runner,
        p0_bears: bears[0],
        p0_card,
        bolt,
    }
}

/// P1 (holding priority) casts Lightning Bolt at P0's Bears, then passes, so P0
/// holds priority with the Bolt on the stack.
fn p1_bolts_p0s_bears(board: &mut PlanechaseStackBoard) {
    drop(
        board
            .runner
            .cast(board.bolt)
            .target_object(board.p0_bears)
            .commit(),
    );
    assert!(board
        .runner
        .state()
        .stack
        .iter()
        .any(|e| e.id == board.bolt));
    pass(&mut board.runner);
    assert!(
        matches!(board.runner.state().waiting_for, WaitingFor::Priority { player } if player == P0),
        "P0 holds priority over the Bolt, got {:?}",
        board.runner.state().waiting_for
    );
}

/// R10b — CR 109.1 + CR 113.8 + CR 901.10: in a two-player Planechase game the
/// leaver's ability on the stack leaves the game with it, while the survivor's
/// spell stays; no CR 800.4a step-4 exile runs.
///
/// Door to Nothingness: "This artifact enters tapped.\n{W}{W}{U}{U}{B}{B}{R}{R}
/// {G}{G}, {T}, Sacrifice this artifact: Target player loses the game."
/// Lightning Bolt: "Lightning Bolt deals 3 damage to any target."
#[test]
fn two_player_planechase_concession_removes_the_leavers_ability_only() {
    let mut board = planechase_stack_board(
        (
            DOOR_TO_NOTHINGNESS,
            DOOR_TO_NOTHINGNESS_TEXT,
            Zone::Battlefield,
        ),
        door_mana(),
    );
    let door = board.p0_card;
    activate_door(&mut board.runner, door, P1);
    let activation = board.runner.state().stack[0].id;
    pass(&mut board.runner);
    p1_bolts_p0s_bears(&mut board);
    let bolt = board.bolt;
    let runner = &mut board.runner;
    // Reach guard: P0's activation and P1's Bolt are both on the stack.
    assert_eq!(runner.state().stack.len(), 2);
    let door_entry = runner
        .state()
        .stack
        .iter()
        .find(|e| e.id == activation)
        .expect("the Door activation is on the stack");
    assert!(matches!(
        door_entry.kind,
        StackEntryKind::ActivatedAbility { .. }
    ));
    assert_eq!(door_entry.controller, P0);

    concede(runner, P0);

    assert_game_over(runner, Some(P1));
    assert!(
        !runner.state().stack.iter().any(|e| e.id == activation),
        "CR 901.10: the leaver's ability leaves the game with it"
    );
    assert_eq!(runner.state().stack.len(), 1);
    assert_eq!(runner.state().stack[0].id, bolt);
    assert_eq!(controller(runner, bolt), P1);
    assert_eq!(
        zone(runner, door),
        Zone::Exile,
        "CR 901.10: owned objects leave"
    );
}

/// R10c — CR 901.10 + CR 901.10b: an ability from a phenomenon is excepted from
/// the leaving planar controller's departure; it stays on the stack, controlled
/// by the new planar controller.
///
/// Mutual Epiphany: "When you encounter Mutual Epiphany, each player draws four
/// cards. (Then planeswalk away from this phenomenon.)"
#[test]
fn two_player_planechase_concession_keeps_the_phenomenon_ability() {
    let db = db_with(&[(MUTUAL_EPIPHANY, MUTUAL_EPIPHANY_TEXT)]);
    let Board { mut runner, .. } = board(FormatConfig::planechase(), 2, |scenario, db| {
        for _ in 0..10 {
            scenario.add_real_card(P0, ISLAND, Zone::Library, db);
            scenario.add_real_card(P1, ISLAND, Zone::Library, db);
        }
    });
    let state = runner.state_mut();
    let face = |name: &str| db.get_face_by_name(name).expect("planar card");
    let start_plane = create_planar_deck_card(state, face("Academy at Tolaria West"), P0);
    let phenomenon = create_planar_deck_card(state, face(MUTUAL_EPIPHANY), P0);
    create_planar_deck_card(state, face("Akoum"), P0);
    state.planar_deck.retain(|&id| id != start_plane);
    state.objects.get_mut(&start_plane).unwrap().face_down = false;
    state.command_zone.push_back(start_plane);
    state.planar_controller = Some(P0);
    restamp_planar_objects_to_controller(state);
    // CR 901.8: the planeswalking ability, seeded as
    // `trigger_batch_after_sba::phenomenon_stays_until_its_encounter_trigger_leaves_the_stack`
    // seeds it.
    let sentinel = planar_ability_sentinel_id(P0);
    state.stack.push_back(StackEntry {
        id: ObjectId(99_999),
        source_id: sentinel,
        controller: P0,
        kind: StackEntryKind::TriggeredAbility {
            source_id: sentinel,
            ability: Box::new(ResolvedAbility::new(
                Effect::Planeswalk,
                vec![],
                sentinel,
                P0,
            )),
            condition: None,
            trigger_event: None,
            description: Some("planeswalk".into()),
            source_name: String::new(),
            subject_match_count: None,
            die_result: None,
            provenance: None,
        },
    });
    let mut encounter = None;
    for _ in 0..30 {
        let state = runner.state();
        assert!(matches!(state.waiting_for, WaitingFor::Priority { .. }));
        if let Some(entry) = state.stack.iter().find(|e| e.source_id == phenomenon) {
            encounter = Some(entry.id);
            break;
        }
        assert!(
            !state.stack.is_empty(),
            "the encounter trigger never arrived"
        );
        pass(&mut runner);
    }
    let encounter = encounter.expect("Mutual Epiphany's encounter trigger is on the stack");
    // Reach guard: the leaving planar controller controls the encounter trigger.
    assert_eq!(
        engine::game::stack::stack_object_controller(
            runner.state(),
            runner
                .state()
                .stack
                .iter()
                .find(|e| e.id == encounter)
                .unwrap()
        ),
        P0
    );

    concede(&mut runner, P0);

    assert_game_over(&runner, Some(P1));
    let entry = runner
        .state()
        .stack
        .iter()
        .find(|e| e.id == encounter)
        .expect("CR 901.10b: the phenomenon's ability stays on the stack");
    assert_eq!(
        entry.controller, P1,
        "CR 901.10b: controlled by the new planar controller"
    );
}

/// R10d — CR 707.10 + CR 901.10: a copy of a spell is owned and controlled by
/// the player under whose control it was put on the stack and has no card, so
/// the leaver's copy of the survivor's Lightning Bolt leaves the game with it,
/// while the survivor's original stays.
///
/// Twincast: "Copy target instant or sorcery spell. You may choose new targets
/// for the copy."
/// Lightning Bolt: "Lightning Bolt deals 3 damage to any target."
#[test]
fn two_player_planechase_concession_removes_the_leavers_spell_copy() {
    let mut board = planechase_stack_board(
        (TWINCAST, TWINCAST_TEXT, Zone::Hand),
        pool(&[ManaType::Blue, ManaType::Blue]),
    );
    pass(&mut board.runner);
    p1_bolts_p0s_bears(&mut board);
    let (twincast, bolt) = (board.p0_card, board.bolt);
    let runner = &mut board.runner;
    cast_at_spell(runner, twincast, bolt);
    resolve_keeping_targets(runner, twincast);
    let copy = runner
        .state()
        .stack
        .iter()
        .map(|e| e.id)
        .find(|&id| id != bolt)
        .expect("Twincast's copy is on the stack");
    // Reach guards: the copy is a P0-controlled spell not represented by a card,
    // above P1's Bolt; Twincast is in P0's graveyard.
    assert_eq!(runner.state().stack.len(), 2);
    let copy_entry = runner.state().stack.iter().find(|e| e.id == copy).unwrap();
    assert_eq!(copy_entry.kind.class(), StackObjectClass::Spell);
    assert_eq!(controller(runner, copy), P0);
    assert!(!runner.state().objects[&copy].is_represented_by_a_card());
    assert_eq!(controller(runner, bolt), P1);
    assert_eq!(zone(runner, twincast), Zone::Graveyard);

    concede(runner, P0);

    assert_game_over(runner, Some(P1));
    assert!(
        !runner.state().stack.iter().any(|e| e.id == copy),
        "CR 707.10 + CR 901.10: the leaver's copy leaves the game with it"
    );
    assert_eq!(runner.state().stack.len(), 1);
    assert_eq!(runner.state().stack[0].id, bolt);
    assert_eq!(controller(runner, bolt), P1);
    assert_eq!(zone(runner, bolt), Zone::Stack);
    assert_eq!(
        zone(runner, copy),
        Zone::Exile,
        "the copy leaves through the player-left-game mover; CR 104.1: no SBA ceases it"
    );
    assert_eq!(
        zone(runner, twincast),
        Zone::Exile,
        "CR 901.10: owned objects leave"
    );
}

/// R10e — CR 901.10: a spell card the leaver controls but does not own stays on
/// the stack, under the leaver's control: CR 901.10 removes owned objects only,
/// and no Planechase rule imposes CR 800.4a's second or fourth step.
///
/// Commandeer: "You may exile two blue cards from your hand rather than pay
/// this spell's mana cost.\nGain control of target noncreature spell. You may
/// choose new targets for it. (If that spell is an artifact, enchantment, or
/// planeswalker, the permanent enters under your control.)"
/// Lightning Bolt: "Lightning Bolt deals 3 damage to any target."
#[test]
fn two_player_planechase_concession_keeps_a_stolen_spell_card_under_the_leaver() {
    let mut board = planechase_stack_board(
        (COMMANDEER, COMMANDEER_TEXT, Zone::Hand),
        pool(&[
            ManaType::Blue,
            ManaType::Blue,
            ManaType::Colorless,
            ManaType::Colorless,
            ManaType::Colorless,
            ManaType::Colorless,
            ManaType::Colorless,
        ]),
    );
    pass(&mut board.runner);
    p1_bolts_p0s_bears(&mut board);
    let (commandeer, bolt) = (board.p0_card, board.bolt);
    let runner = &mut board.runner;
    cast_at_spell(runner, commandeer, bolt);
    resolve_keeping_targets(runner, commandeer);
    // Reach guards: P0 controls P1's Bolt card on the stack.
    assert!(runner.state().stack.iter().any(|e| e.id == bolt));
    assert_eq!(controller(runner, bolt), P0);
    assert!(runner.state().objects[&bolt].is_represented_by_a_card());
    assert_eq!(runner.state().objects[&bolt].owner, P1);
    assert_eq!(zone(runner, commandeer), Zone::Graveyard);

    concede(runner, P0);

    assert_game_over(runner, Some(P1));
    assert_eq!(runner.state().stack.len(), 1);
    assert_eq!(runner.state().stack[0].id, bolt);
    assert_eq!(zone(runner, bolt), Zone::Stack);
    assert_eq!(
        controller(runner, bolt),
        P0,
        "no Planechase rule ends the leaver's control effect"
    );
    assert_eq!(
        zone(runner, commandeer),
        Zone::Exile,
        "CR 901.10: owned objects leave"
    );
}

/// R11 — CR 104.2a: a Horde seat that leaves a two-seat Horde game has left
/// even though its library and creatures remain, so the survivor wins, and the
/// Horde's board stays (CR 104.1).
#[test]
fn two_seat_horde_departure_ends_the_game_and_keeps_the_board() {
    let Board {
        mut runner,
        bears,
        islands,
    } = board(
        FormatConfig::horde(ChallengeDeck::CybermanHorde.default_ruleset()),
        2,
        |_, _| {},
    );

    let events = concede(&mut runner, P0);

    assert!(has_event(&events, |e| matches!(
        e,
        GameEvent::PlayerEliminated { player_id } if *player_id == P0
    )));
    assert_game_over(&runner, Some(P1));
    assert_eq!(zone(&runner, bears[0]), Zone::Battlefield);
    assert_eq!(zone(&runner, islands[0]), Zone::Library);
}

/// R12 — CR 104.1 + CR 100.4: a best-of-three game ended by a two-player
/// concession moves to sideboarding with the loser's board kept for the
/// between-games review.
#[test]
fn best_of_three_concession_keeps_the_board_between_games() {
    let Board {
        mut runner, bears, ..
    } = two_player_board(|_, _| {});
    runner.state_mut().set_match_config(MatchConfig {
        match_type: MatchType::Bo3,
        ..Default::default()
    });
    let game_number = runner.state().game_number;

    concede(&mut runner, P1);

    assert_eq!(runner.state().match_phase, MatchPhase::BetweenGames);
    assert_eq!(runner.state().match_score.p0_wins, 1);
    assert!(
        matches!(
            runner.state().waiting_for,
            WaitingFor::BetweenGamesSideboard { .. }
        ),
        "got {:?}",
        runner.state().waiting_for
    );
    assert_eq!(zone(&runner, bears[1]), Zone::Battlefield);
    assert_eq!(game_on_board(runner.state()), game_number);
}

/// R13 — CR 726.4 + CR 726.2 + CR 603.3 + CR 104.1: the initiative still passes
/// to the active player as its holder leaves a two-player game, but the venture
/// trigger waits for the next time a player would receive priority, which a
/// finished game never reaches.
#[test]
fn two_player_initiative_passes_without_a_venture_on_the_finished_stack() {
    let Board { mut runner, .. } = two_player_board(|_, _| {});
    runner.state_mut().initiative = Some(P1);

    let events = concede(&mut runner, P1);

    assert!(has_event(&events, |e| matches!(
        e,
        GameEvent::InitiativeTaken { player_id } if *player_id == P0
    )));
    assert_game_over(&runner, Some(P0));
    assert_eq!(runner.state().initiative, Some(P0));
    assert!(runner.state().stack.is_empty());
    assert!(runner.state().deferred_triggers.is_empty());
}
