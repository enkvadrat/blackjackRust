use rand::seq::SliceRandom;
use serde::Deserialize;
use serde::Serialize;

const MAX_PLAYERS: u8 = 5;
const BLACKJACK: u8 = 21;
const STARTING_MONEY: u32 = 20;
pub const MINIMUM_BET: u32 = 1; // dollars
const ESS_HIGH: u8 = 11;
const ESS_LOW: u8 = 1;

pub const MINIMUM_PLAYERS_TO_START: usize = 2;
pub const ROUND_END_DELAY_SECONDS: usize = 5;

#[derive(Debug, Clone, Copy)]
pub enum Suit {
    Clubs,    // (♣)
    Diamonds, // (♦)
    Hearts,   // (♥)
    Spades,   // (♠)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Phase {
    Waiting,
    Betting,
    //    Deal,
    PlayerTurns,
    DealerTurn,
    Compare,
    EndRound,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum CardValue {
    Ace,
    Normal(u8),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum HandValue {
    Value(u8),
    Bust,
}
type Cards = Vec<Card>;

#[derive(Debug, Clone, Copy)]
pub struct Card {
    pub rank: u8, // WARN ace is 1 DO NOT USE 13
    pub suit: Suit,
}

// TODO replace busted and standing with an enum...
// you cannot stand if you have busted
// maybe it can be PlayerState?
pub struct Player {
    id: usize,
    pub money: u32,
    cards: Cards,
    standing: bool,
    busted: bool,
    pub bet: Option<u32>,
    //connected: bool,
}
pub struct GameState {
    pub started: bool, // do we need this or can this simply be a phase/waiting phase
    number_of_rounds: usize,
    deck: Cards,
    dealer: Cards,
    pub players: Vec<Option<Player>>, //if you want to keep the players place in the room
    //you want the player to remain even after disconnecting use connected bool field on the player instead.
    // players: Vec<Player>,
    pub phase: Phase,
    pub round_end_start_time: Option<tokio::time::Instant>, // should probably not be here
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

impl GameState {
    pub fn new() -> GameState {
        Self {
            started: false,
            number_of_rounds: 0,
            deck: shuffle_deck(generate_deck()),
            dealer: vec![],
            players: vec![],
            phase: Phase::Waiting,
            round_end_start_time: None,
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
        self.round_end_start_time = None;
        self.phase = Phase::Betting;
        log::info!(
            "Round {} started. Phase: {:?}",
            self.number_of_rounds,
            self.phase
        );
    }

    pub fn add_player(&mut self, id: usize) {
        // TODO handle recconects and max players
        // and duplicated players
        // also add to empy slot instead of to end if there is empty slots
        self.players.push(Some(Player::new(id)));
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
            log::info!("Player {} removed.", id)
        }
    }

    pub fn handle_action(&mut self, player_id: usize, action: PlayerAction) -> Result<(), String> {
        let current_player_id_turn = self.current_player_turn();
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
                if Some(player_id) != current_player_id_turn {
                    return Err("Not your turn".to_string());
                }
                if player.standing || player.busted {
                    return Err("You can't hit now".to_string());
                }

                // TODO handle empty deck
                if let Some(card) = self.deck.pop() {
                    player.cards.push(card);
                    if let HandValue::Bust = hand_value(&player.cards) {
                        player.busted = true;
                    }
                }
                Ok(())
            }
            (Phase::PlayerTurns, PlayerAction::Stand) => {
                if Some(player_id) != current_player_id_turn {
                    return Err("Not your turn".to_string());
                }
                if player.busted {
                    return Err("You are busted, you cannot stand.".to_string());
                }

                player.standing = true;
                Ok(())
            }

            (_, PlayerAction::PlaceBet { .. }) => {
                Err("Can only place bets during betting phase".to_string())
            }
            (_, PlayerAction::Hit) => Err("Can only hit during player turns".to_string()),
            (_, PlayerAction::Stand) => Err("Can only stand during player turns".to_string()),
        }
    }
    pub fn current_player_turn(&self) -> Option<usize> {
        // this is probably not correct cause it will let a player that hits hit multiple times
        // until they stand... and then it will got to the next player

        if self.phase != Phase::PlayerTurns {
            return None;
        }

        let active_players: Vec<usize> = self
            .players
            .iter()
            .flatten()
            .filter(|p| p.bet.is_some() && !p.standing && !p.busted && p.bet.is_some())
            .map(|p| p.id)
            .collect();
        if active_players.is_empty() {
            None
        } else {
            Some(active_players[0])
        }
    }

    pub fn deal_initial_cards(&mut self) {
        // Deal two cards to each player
        for _ in 0..2 {
            for player in &mut self.players.iter_mut().flatten() {
                if player.bet.is_some() {
                    // TODO handle empty deck
                    if let Some(card) = self.deck.pop() {
                        player.cards.push(card);
                    }
                }
            }

            // TODO handle empty deck
            if let Some(card) = self.deck.pop() {
                self.dealer.push(card)
            }
        }
        self.phase = Phase::PlayerTurns;
    }

    pub fn dealer_turn(&mut self) {
        // maybe the dealer  should not take all cards at once

        let mut dealer_hand_value_enum = hand_value(&self.dealer);
        // Dealer hits on 16 or less, stands on 17 or more
        while let HandValue::Value(v) = dealer_hand_value_enum {
            if v <= 16 {
                // TODO handle empty deck
                if let Some(card) = self.deck.pop() {
                    self.dealer.push(card);
                    dealer_hand_value_enum = hand_value(&self.dealer);
                } else {
                    // deck empty...
                    break;
                }
            } else {
                log::info!("Dealer stands");
                break;
            }
        }
        if let HandValue::Bust = dealer_hand_value_enum {
            log::info!("Dealer busts")
        }
        self.phase = Phase::Compare;
    }

    pub fn compare_hands(&mut self) {
        let dealer_value = hand_value(&self.dealer);

        for player in &mut self
            .players
            .iter_mut()
            .flatten()
            .filter(|p| p.bet.is_some())
        {
            let bet = player.bet.expect("Safe due to is_some check above");
            let player_value = hand_value(&player.cards);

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
                    std::cmp::Ordering::Equal => { /*Push*/ }
                },
            }
        }
        self.phase = Phase::EndRound;
        self.round_end_start_time = Some(tokio::time::Instant::now()); // time for delay
    }

    pub fn to_view(&self, player_id: Option<usize>) -> GameStateView {
        let dealer_cards: Vec<CardView> = match self.phase {
            Phase::PlayerTurns | Phase::Betting | Phase::Waiting => {
                // Only show the first dealer card during player turns/betting
                //  TODO show the seconds card as hidden
                if let Some(card) = self.dealer.first() {
                    vec![card.into()]
                } else {
                    vec![]
                }
            }
            _ => {
                // Show all dealer cards otherwise
                self.dealer.iter().map(|c| c.into()).collect()
            }
        };

        let players = self
            .players
            .iter()
            .flatten()
            .map(|p| PlayerView {
                id: p.id,
                //name: p.name.clone(),
                cards: p.cards.iter().map(|c| c.into()).collect(),
                money: p.money,
                bet: p.bet,
                standing: p.standing,
                busted: p.busted,
            })
            .collect();

        let player_cards: &[Card] = player_id
            .and_then(|id| {
                self.players
                    .iter()
                    .flatten()
                    .find(|p| p.id == id)
                    .map(|p| &p.cards)
            })
            .map_or(&[], |v| v);

        let your_cards = player_cards.iter().map(|c| c.into()).collect();

        let your_hand_value = hand_value(&player_cards);

        GameStateView {
            number_of_rounds: self.number_of_rounds,
            dealer: dealer_cards,
            players,
            phase: self.phase.clone(),
            current_player_turn: self.current_player_turn(),
            your_cards,
            your_id: player_id,
            your_hand_value,
        }
    }
}
impl From<&Card> for CardView {
    fn from(card: &Card) -> Self {
        let rank = card.rank_to_string();

        let suit = card.suit_to_string().to_string();
        CardView {
            rank,
            suit,
            value: card.value(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct PlayerView {
    pub id: usize,
    //name: String,
    pub cards: Vec<CardView>, // show other players cards
    pub money: u32,
    pub bet: Option<u32>,
    pub standing: bool,
    pub busted: bool,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct CardView {
    pub rank: String,
    pub suit: String,
    pub value: CardValue,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GameStateView {
    pub number_of_rounds: usize,
    pub dealer: Vec<CardView>,
    pub players: Vec<PlayerView>,
    pub phase: Phase,
    pub current_player_turn: Option<usize>,
    pub your_cards: Vec<CardView>,
    pub your_id: Option<usize>,
    pub your_hand_value: HandValue,
}

fn hand_value(cards: &[Card]) -> HandValue {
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
            1 => "A".to_string(),
            11 => "J".to_string(),
            12 => "Q".to_string(),
            13 => "K".to_string(),
            r => r.to_string(),
        }
    }

    // this should probably be an impl on the enum itself
    fn suit_to_string(&self) -> &'static str {
        let suit = match self.suit {
            Suit::Clubs => "♣",
            Suit::Diamonds => "♦",
            Suit::Hearts => "♥",
            Suit::Spades => "♠",
        };
        suit
    }
}

// TODO implement the other actions
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(tag = "type")]
pub enum PlayerAction {
    Hit,
    Stand,
    //  DoubleDown,
    // Split,
    // Surrender,
    PlaceBet { amount: u32 },
    //BuyInsurance { amount: u32 },
}
