//lets send the state of the game on every

use actix_web::{App, Error, HttpRequest, HttpResponse, HttpServer, rt, web};
use actix_ws::AggregatedMessage;
use futures_util::StreamExt as _;

use dotenvy::dotenv;
use serde::Serialize;
use std::env;

mod blackjack {
    use rand::seq::SliceRandom;
    use serde::Deserialize;

    const MAX_PLAYERS: u8 = 5;
    const BLACKJACK: u8 = 21;
    const STARTING_MONEY: u32 = 20;
    const MINIMUM_BET: u32 = 1; // dollars

    //#[derive(Debug)]
    enum Phase {
        Deal,
        Compare,
        StandOrHit,
    }

    // could have lifetimes but not worth it
    #[derive(Debug, Clone, Copy)]
    pub enum Suit {
        Clubs,    // (♣)
        Diamonds, // (♦)
        Hearts,   // (♥)
        Spades,   // (♠)
    }

    // how do you calculate the dealers handvalue?
    fn player_win_round(player: HandValue, dealer: HandValue) -> bool {
        match player {
            HandValue::Bust => false,
            HandValue::Value(player_v) => {
                match dealer {
                    HandValue::Bust => true,
                    HandValue::Value(dealer_v) => {
                        match dealer_v.cmp(&player_v) {
                            std::cmp::Ordering::Less => true,
                            std::cmp::Ordering::Greater => false,
                            std::cmp::Ordering::Equal => false, // TODO implement push (you get your money back)
                        }
                    }
                }
            }
        }
    }

    struct GameState {
        started: bool,
        number_of_rounds: u8,
        deck: Cards, // always 52 so we could stack alloc, we do not need Vec, actually if we
        // really wanted to we could only have referenses ...
        dealer: (Option<Card>, Option<Card>), // maybe the dealers second card are actally drawn but face down...
        players: Vec<Option<Player>>,
        phase: Phase,
    }
    impl GameState {
        fn new() -> GameState {
            Self {
                started: false,
                // maybe we could store events in the rounds so you could
                // replay them
                number_of_rounds: 0,
                deck: shuffle_deck(generate_deck()),
                dealer: (None, None),
                players: vec![],
                phase: Phase::Deal, // maybe players should bet first?
            }
        }
        // maybe we will need to deal one at a time
        // then maybe creating a custom iterators will come in handy
        fn deal(&mut self) {
            for player in self.players.iter_mut().flatten() {
                // idk what happens if the deck runs ou????
                //maybe we will need a new deck
                let card_draw = self.deck.pop().unwrap();

                match player.choise {
                    Some(Choise::Hit) | None => {
                        player.cards.push(card_draw);
                    }
                    Some(Choise::Stand) => {}
                }
                // TODO broadcast
            }
        }
        fn act_on_phase(&mut self) {
            match self.phase {
                Phase::Compare => {}
                Phase::StandOrHit => {
                    // WARN this may be not correct
                    // we should compare when all the players have stand
                    // after every choise we should deal and then the players can contineu
                    //
                    let all_players_chosed =
                        self.players.iter().flatten().all(|p| p.choise.is_some());

                    if all_players_chosed {
                        self.phase = Phase::Deal;
                    }
                }
                Phase::Deal => {}
            }
        }
        // fn new_round -> {}
    }
    //struct PulicGameState {}

    #[derive(Debug, Clone, Copy)]
    enum CardValue {
        Ess,
        Normal(u8),
    }

    //impl CardValue {}

    enum HandValue {
        Value(u8),
        Bust,
    }

    type Cards = Vec<Card>;

    fn hand_value(cards: &Cards) -> HandValue {
        let esses: Vec<_> = cards
            .iter()
            .map(|c| c.value())
            .filter(|v| matches!(v, CardValue::Ess))
            .collect();

        let normal_values: Vec<u8> = cards
            .iter()
            .map(|c| c.value())
            .filter_map(|v| {
                if let CardValue::Normal(val) = v {
                    Some(val)
                } else {
                    None
                }
            })
            .collect();

        let normal_sum: u8 = normal_values.iter().sum();

        let mut sum = normal_sum + esses.iter().map(|_| ESS_HIGH).sum::<u8>();

        if sum > BLACKJACK {
            for ess in esses {
                let diff = ESS_HIGH - ESS_LOW;
                sum -= diff;
                if sum <= BLACKJACK {
                    break;
                }
            }
        }
        if sum > BLACKJACK {
            HandValue::Bust
        } else {
            HandValue::Value(sum)
        }
    }
    #[derive(Debug, Clone, Copy)]
    pub struct Card {
        pub rank: u8, // WARN ace is 1 DO NOT USE 13
        pub suit: Suit,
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
        fn value(self: Card) -> CardValue {
            match self.rank {
                1 => CardValue::Ess,
                clothed if clothed > 9 => CardValue::Normal(10),
                _ => CardValue::Normal(self.rank),
            }
        }
    }

    // maybe should be in another module
    #[derive(Debug, Deserialize, Clone)]
    #[serde(tag = "type")]
    pub enum PlayerAction {
        // Basic actions
        Hit,
        Stand,
        //  DoubleDown,
        // Split,
        // Surrender,

        // Betting actions
        PlaceBet { amount: u32 },
        //BuyInsurance { amount: u32 },

        //Game start action
        //StartGame,
    }

    /// public info info all players should know this
    struct Player {
        money: u32,
        cards: Cards,
        choise: Option<Choise>,
        bet: Option<u32>,
    }
    enum Choise {
        Hit,
        Stand,
    }

    const ESS_HIGH: u8 = 11;
    const ESS_LOW: u8 = 1;
}
use blackjack::Suit;

impl blackjack::Card {
    fn image_path(self) -> String {
        let suit = match self.suit {
            Suit::Clubs => "c",
            Suit::Hearts => "h",
            Suit::Spades => "s",
            Suit::Diamonds => "d",
        };
        format!("cards/{}-{}.png", self.rank.to_string(), suit)
    }
}

use actix_web::{Responder, get};
use tera::{Context, Tera};

#[get("/")]
async fn index(tmpl: web::Data<Tera>) -> impl Responder {
    let mut ctx = Context::new();
    ctx.insert("title", &"Tera and Actix Web");
    ctx.insert("name", &"User");
    let rendered = tmpl.render("index.html", &ctx).unwrap();
    HttpResponse::Ok().body(rendered)
}

async fn echo(req: HttpRequest, stream: web::Payload) -> Result<HttpResponse, Error> {
    let (res, mut session, stream) = actix_ws::handle(&req, stream)?;

    let mut stream = stream
        .aggregate_continuations()
        // aggregate continuation frames up to 1MiB
        .max_continuation_size(2_usize.pow(20));

    // start task but don't wait for it
    rt::spawn(async move {
        // receive messages from websocket
        while let Some(msg) = stream.next().await {
            match msg {
                Ok(AggregatedMessage::Text(text)) => {
                    // echo text message
                    session.text(text).await.unwrap();
                }

                Ok(AggregatedMessage::Binary(bin)) => {
                    // echo binary message
                    session.binary(bin).await.unwrap();
                }

                Ok(AggregatedMessage::Ping(msg)) => {
                    // respond to PING frame with PONG frame
                    session.pong(&msg).await.unwrap();
                }

                _ => {}
            }
        }
    });

    // respond immediately with response connected to WS session
    Ok(res)
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    dotenv().unwrap();

    // should maybe use env var for where the templates should be
    let tera = Tera::new("templates/**/*").unwrap();

    HttpServer::new(move || {
        App::new()
            .service(index)
            .app_data(web::Data::new(tera.clone()))
            .route("/echo", web::get().to(echo))
    })
    .bind((
        env::var("ADDRESS").unwrap_or("127.0.0.1".to_owned()),
        env::var("PORT")
            .ok()
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(8080),
    ))?
    .run()
    .await
}
