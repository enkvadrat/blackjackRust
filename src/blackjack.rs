use rand::seq::SliceRandom;
use serde::Deserialize;
use serde::Serialize;

const MAX_PLAYERS: u8 = 5;
const BLACKJACK: u8 = 21;
const STARTING_MONEY: u32 = 20;
const MINIMUM_BET: u32 = 1; // dollars
const ESS_HIGH: u8 = 11;
const ESS_LOW: u8 = 1;

#[derive(Debug, Clone, Copy)]
pub enum Suit {
    Clubs,    // (♣)
    Diamonds, // (♦)
    Hearts,   // (♥)
    Spades,   // (♠)
}

//#[derive(Debug)]
//enum Phase {
//    Deal,
//    Compare,
//    StandOrHit,
//}
#[derive(Debug, Clone, Serialize)]
pub enum Phase {
    Waiting,
    Betting,
    //    Deal,
    PlayerTurns,
    DealerTurn,
    Compare,
    EndRound,
}
#[derive(Debug, Clone, Copy, Serialize)]
enum CardValue {
    Ace,
    Normal(u8),
}

#[derive(Debug, Clone, Copy)]
enum HandValue {
    Value(u8),
    Bust,
}
type Cards = Vec<Card>;

#[derive(Debug, Clone, Copy)]
pub struct Card {
    pub rank: u8, // WARN ace is 1 DO NOT USE 13
    pub suit: Suit,
}

/// public info info all players should know this
pub struct Player {
    id: usize,
    money: u32,
    cards: Cards,
    standing: bool,
    busted: bool,
    //choise: Option<Choise>,
    pub bet: Option<u32>,
    //connected: bool,
}
enum Choise {
    Hit,
    Stand,
}
pub struct GameState {
    pub started: bool,
    number_of_rounds: usize,
    deck: Cards, // always 52 so we could stack alloc, we do not need Vec, actually if we
    // really wanted to we could only have referenses ...
    dealer: Cards, // maybe the dealers second card are actally drawn but face down...
    pub players: Vec<Option<Player>>, //if you want to keep the players place in the room
    //you want the player to remain even after disconnecting use connected bool field on the player instead.
    // players: Vec<Player>,
    pub phase: Phase,
}

impl Player {
    fn new(id: usize) -> Self {
        Self {
            id,
            money: STARTING_MONEY,
            cards: Vec::new(),
            standing: false,
            bet: None,
            busted: false,
        }
    }
}

// how do you calculate the dealers handvalue?
//fn player_win_round(player: HandValue, dealer: HandValue) -> bool {
//    match player {
//        HandValue::Bust => false,
//        HandValue::Value(player_v) => {
//            match dealer {
//                HandValue::Bust => true,
//                HandValue::Value(dealer_v) => {
//                    match dealer_v.cmp(&player_v) {
//                        std::cmp::Ordering::Less => true,
//                        std::cmp::Ordering::Greater => false,
//                        std::cmp::Ordering::Equal => false, // TODO implement push (you get your money back)
//                    }
//                }
//            }
//        }
//    }
//}
impl GameState {
    pub fn new() -> GameState {
        Self {
            started: false,
            // maybe we could store events in the rounds so you could
            // replay them
            number_of_rounds: 0,
            deck: shuffle_deck(generate_deck()),
            dealer: vec![],
            players: vec![],
            phase: Phase::Waiting,
        }
    }

    pub fn start_round(&mut self) {
        self.number_of_rounds += 1;
        self.deck = shuffle_deck(generate_deck());
        self.dealer = vec![];
        for player in &mut self.players.iter_mut().flatten() {
            player.cards.clear();
            player.standing = false;
            player.busted = false;
            player.bet = None;
        }
        self.phase = Phase::Betting;
    }

    pub fn add_player(&mut self, id: usize) -> usize {
        self.players.push(Some(Player::new(id)));

        // start game if at least 2 players.
        // we could also instead start the game when the first player chooses
        if self.players.iter().flatten().count() >= 2 && !self.started {
            self.started = true;
            self.start_round();
        }
        id
    }
    pub fn remove_player(&mut self, id: usize) {
        let mut found_index: Option<usize> = None;

        for (index, player_option) in self.players.iter().enumerate() {
            if let Some(player) = player_option {
                if player.id == id {
                    found_index = Some(index);
                    break;
                }
            }
        }

        if let Some(index) = found_index {
            self.players[index] = None;
        }

        if self.players.iter().flatten().count() == 0 {
            log::info!("All players disconnected. Resetting game.");
            *self = GameState::new();
        }
    }

    pub fn handle_action(&mut self, player_id: usize, action: PlayerAction) -> Result<(), String> {
        let current_player_turn = self.current_player_turn();
        let player = match self
            .players
            .iter_mut()
            .flatten()
            .find(|p| p.id == player_id)
        {
            Some(p) => p,
            None => return Err("Player not found".to_string()),
        };

        match (&self.phase, action) {
            (Phase::Betting, PlayerAction::PlaceBet { amount }) => {
                if amount < MINIMUM_BET {
                    return Err(format!("Minimum bet is ${}", MINIMUM_BET));
                }
                if amount > player.money {
                    return Err("Not enough money".to_string());
                }
                player.bet = Some(amount);
                Ok(())
            }
            (Phase::PlayerTurns, PlayerAction::Hit) => {
                if Some(player_id) != current_player_turn {
                    return Err("Not your turn".to_string());
                }
                if player.standing || player.busted {
                    return Err("You can't hit now".to_string());
                }

                if let Some(card) = self.deck.pop() {
                    player.cards.push(card);
                    if let HandValue::Bust = hand_value(&player.cards) {
                        player.busted = true;
                        self.set_phase_to_dealer_if_no_player_left();
                    }
                }
                Ok(())
            }
            (Phase::PlayerTurns, PlayerAction::Stand) => {
                if Some(player_id) != current_player_turn {
                    return Err("Not your turn".to_string());
                }
                player.standing = true;
                self.set_phase_to_dealer_if_no_player_left();
                Ok(())
            }

            (_, PlayerAction::PlaceBet { .. }) => {
                Err("Can only place bets during betting phase".to_string())
            }
            (_, PlayerAction::Hit) => Err("Can only hit during player turns".to_string()),
            (_, PlayerAction::Stand) => Err("Can only stand during player turns".to_string()),
        }
    }
    fn set_phase_to_dealer_if_no_player_left(&mut self) {
        if let None = self.current_player_turn() {
            self.phase = Phase::DealerTurn;
        }
    }
    fn current_player_turn(&self) -> Option<usize> {
        let active_players: Vec<usize> = self
            .players
            .iter()
            .flatten()
            .filter(|p| p.bet.is_some() && !p.standing && !p.busted)
            .map(|p| p.id)
            .collect();
        if active_players.is_empty() {
            None
        } else {
            Some(active_players[0])
        }
    }
    /*
    fn next_player_turn(&mut self) {
        let active_players: Vec<usize> = self
            .players
            .iter()
            .flatten()
            .filter(|p| p.bet.is_some() && !p.standing && !p.busted)
            .map(|p| p.id)
            .collect();

        if active_players.is_empty() {
            self.phase = Phase::DealerTurn;
            self.current_player_turn = None;
        } else {
            if let Some(current) = self.current_player_turn {
                let pos = active_players.iter().position(|&id| id == current).unwrap();
                self.current_player_turn = Some(active_players[(pos + 1) % active_players.len()]);
            } else {
                self.current_player_turn = Some(active_players[0]);
            }
        }
    }
    */

    pub fn deal_initial_cards(&mut self) {
        // Deal two cards to each player
        for _ in 0..2 {
            for player in &mut self.players.iter_mut().flatten() {
                if player.bet.is_some() {
                    if let Some(card) = self.deck.pop() {
                        player.cards.push(card);
                    }
                }
            }

            if let Some(card) = self.deck.pop() {
                self.dealer.push(card)
            }
        }
        self.phase = Phase::PlayerTurns;
        self.set_phase_to_dealer_if_no_player_left();
    }

    pub fn dealer_turn(&mut self) {
        let mut dealer_hand_value = match hand_value(&self.dealer) {
            HandValue::Value(v) => v,
            HandValue::Bust => {
                self.phase = Phase::Compare;
                //self.compare_hands();
                return;
            }
        };

        // Dealer hits on 16 or less, stands on 17 or more
        while dealer_hand_value <= 16 {
            if let Some(card) = self.deck.pop() {
                self.dealer.push(card);
                dealer_hand_value = match hand_value(&self.dealer) {
                    HandValue::Value(v) => v,
                    HandValue::Bust => {
                        self.phase = Phase::Compare;
                        //self.compare_hands();
                        return;
                    }
                };
            } else {
                // deck empty...
                break;
            }
        }
        self.phase = Phase::Compare;
        //self.compare_hands();
    }

    pub fn compare_hands(&mut self) {
        let dealer_cards = &self.dealer;
        let dealer_value = hand_value(&dealer_cards);

        for player in &mut self
            .players
            .iter_mut()
            .flatten()
            .filter(|p| p.bet.is_some())
        {
            let player_value = hand_value(&player.cards);
            let bet = player.bet.unwrap();

            match (player_value, dealer_value) {
                (HandValue::Bust, _) => {
                    player.money -= bet;
                }
                (_, HandValue::Bust) => {
                    player.money += bet;
                }
                (HandValue::Value(p), HandValue::Value(d)) => match p.cmp(&d) {
                    std::cmp::Ordering::Greater => player.money += bet,
                    std::cmp::Ordering::Less => player.money -= bet,
                    std::cmp::Ordering::Equal => {}
                },
            }
        }
        self.phase = Phase::EndRound;
    }

    // idk if this is correct
    //fn are_all_players_finished(&self) -> bool {
    //    self.players
    //        .iter()
    //        .flatten()
    //        .filter(|p| p.bet.is_some())
    //        .all(|p| p.standing || p.busted)
    //}

    //// idk if this is correct
    //fn are_all_players_betting(&self) -> bool {
    //    let connected_players_count = self.players.iter().flatten().count();
    //    if connected_players_count == 0 {
    //        return false; // Cannot start if no one is connected
    //    }
    //    let players_who_bet_count = self
    //        .players
    //        .iter()
    //        .flatten()
    //        .filter(|p| p.bet.is_some())
    //        .count();
    //    players_who_bet_count == connected_players_count
    //}
    pub fn to_view(&self, player_id: Option<usize>) -> GameStateView {
        let dealer_cards: Vec<CardView> = match self.phase {
            Phase::PlayerTurns | Phase::Betting | Phase::Waiting => {
                // Only show the first dealer card during player turns/betting
                if let Some(card) = self.dealer.first() {
                    vec![(*card).into()]
                } else {
                    vec![]
                }
            }
            _ => {
                // Show all dealer cards otherwise
                self.dealer.iter().map(|&c| c.into()).collect()
            }
        };

        let players = self
            .players
            .iter()
            .flatten()
            .map(|p| PlayerView {
                id: p.id,
                //name: p.name.clone(),
                // cards: Cards,
                money: p.money,
                bet: p.bet,
                standing: p.standing,
                busted: p.busted,
            })
            .collect();

        let your_cards = player_id.and_then(|id| {
            self.players
                .iter()
                .flatten()
                .find(|p| p.id == id)
                .map(|p| p.cards.iter().map(|&c| c.into()).collect())
        });

        GameStateView {
            number_of_rounds: self.number_of_rounds,
            dealer: dealer_cards,
            players,
            phase: self.phase.clone(),
            current_player_turn: self.current_player_turn(),
            your_cards,
            your_id: player_id,
        }
    }
} // maybe we do not need these and why should you not be able to view other players cards
#[derive(Serialize, Debug)]
struct PlayerView {
    id: usize,
    //name: String,
    //cards: Cards,
    money: u32,
    bet: Option<u32>,
    standing: bool,
    busted: bool,
}

#[derive(Serialize, Debug)]
struct CardView {
    rank: String,
    suit: String,
    value: CardValue,
}
impl From<Card> for CardView {
    fn from(card: Card) -> Self {
        let rank = card.rank_to_string();

        let suit = card.suit_to_string();
        CardView {
            rank,
            suit,
            value: card.value(),
        }
    }
}
#[derive(Serialize, Debug)]
pub struct GameStateView {
    pub number_of_rounds: usize,
    pub dealer: Vec<CardView>,
    pub players: Vec<PlayerView>,
    pub phase: Phase,
    pub current_player_turn: Option<usize>,
    pub your_cards: Option<Vec<CardView>>,
    pub your_id: Option<usize>,
}

fn hand_value(cards: &Cards) -> HandValue {
    let mut sum = 0;
    let mut aces = 0;

    for card in cards {
        match card.value() {
            CardValue::Ace => {
                sum += ESS_HIGH;
                aces += 1;
            }
            CardValue::Normal(val) => sum += val,
        }
    }

    while sum > BLACKJACK && aces > 0 {
        sum -= ESS_HIGH - ESS_LOW;
        aces -= 1;
    }

    if sum > BLACKJACK {
        HandValue::Bust
    } else {
        HandValue::Value(sum)
    }
}

fn generate_deck() -> Cards {
    let mut deck = Vec::new();
    let suits = [Suit::Hearts, Suit::Diamonds, Suit::Clubs, Suit::Spades];
    for suit in suits.iter().copied() {
        for rank in 1..=13 {
            deck.push(Card { rank, suit });
        }
    }
    assert!(deck.len() == 52);
    deck
}

fn shuffle_deck(mut deck: Cards) -> Cards {
    let mut rng = rand::rng();
    deck.shuffle(&mut rng);
    deck
}

impl Card {
    fn value(self) -> CardValue {
        match self.rank {
            1 => CardValue::Ace,
            r if r > 9 => CardValue::Normal(10), // clothed cards
            r => CardValue::Normal(r),
        }
    }
    fn rank_to_string(&self) -> String {
        match self.rank {
            1 => "Ace".to_string(),
            11 => "Jack".to_string(),
            12 => "Queen".to_string(),
            13 => "King".to_string(),
            r => r.to_string(),
        }
    }

    fn suit_to_string(&self) -> String {
        let suit = match self.suit {
            Suit::Clubs => "Clubs",
            Suit::Diamonds => "Diamonds",
            Suit::Hearts => "Hearts",
            Suit::Spades => "Spades",
        };
        suit.to_string()
    }
}

// maybe should be in another module
#[derive(Debug, Deserialize, Clone)]
#[serde(tag = "type")]
pub enum PlayerAction {
    Hit,
    Stand,
    //  DoubleDown,
    // Split,
    // Surrender,
    PlaceBet { amount: u32 },
    //BuyInsurance { amount: u32 },

    //StartGame,
}
