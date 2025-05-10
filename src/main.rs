mod blackjack;
use blackjack::GameState;
use blackjack::Suit;

use dotenvy::dotenv;
use futures_util::SinkExt;
use futures_util::{FutureExt, StreamExt, TryFutureExt};
use std::any::Any;
use std::collections::HashMap;
use std::env;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::Mutex;
use tokio::sync::broadcast;
use tokio::sync::{RwLock, mpsc};
use tokio_stream::wrappers::UnboundedReceiverStream;
use warp::ws::Message;
use warp::{Filter, Reply};

static NEXT_USER_ID: AtomicUsize = AtomicUsize::new(1);

type Clients = Arc<RwLock<HashMap<usize, mpsc::UnboundedSender<Message>>>>;
type Game = Arc<Mutex<GameState>>;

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

//use tera::{Context, Tera};
//#[get("/")]
//async fn index(tmpl: web::Data<Tera>) -> impl Responder {
//    let mut ctx = Context::new();
//    ctx.insert("title", &"Tera and Actix Web");
//    ctx.insert("name", &"User");
//    let rendered = tmpl.render("index.html", &ctx).unwrap();
//    HttpResponse::Ok().body(rendered)
//}
//
use blackjack::Phase;
use blackjack::PlayerAction;

async fn handle_connection(ws: warp::ws::WebSocket, game: Game, clients: Clients) {
    let player_id = NEXT_USER_ID.fetch_add(1, Ordering::Relaxed);
    log::info!("Client connected id: {}", player_id);

    let (mut ws_tx, mut ws_rx) = ws.split();
    let (tx, rx) = mpsc::unbounded_channel();
    let mut rx = UnboundedReceiverStream::new(rx);

    tokio::task::spawn(async move {
        while let Some(message) = rx.next().await {
            ws_tx
                .send(message)
                .unwrap_or_else(|e| {
                    log::error!("Websocket send error: {}", e);
                })
                .await;
        }
    });
    // add to users
    clients.write().await.insert(player_id, tx.clone());
    let initial_state;
    {
        let mut game_guard = game.lock().await;
        game_guard.add_player(player_id);
        initial_state = game_guard.to_view(Some(player_id));
    } // lock released 

    // Send initial state
    if let Ok(json) = serde_json::to_string(&initial_state) {
        let _ = tx.send(warp::ws::Message::text(json));
    } else {
        log::warn!(
            // maybe we should panic if we fail to serialize
            "Failed to serialize game state to JSON for player {}: {:?}",
            player_id,
            initial_state
        );
    }
    // Handle incoming messages

    while let Some(result) = ws_rx.next().await {
        match result {
            Ok(msg) => {
                if !msg.is_text() {
                    continue;
                }

                if let Ok(text) = msg.to_str() {
                    if let Ok(action) = serde_json::from_str::<PlayerAction>(text) {
                        let mut game_guard = game.lock().await;
                        match game_guard.handle_action(player_id, action.clone()) {
                            Err(e) => {
                                log::warn!(
                                    "Error handling player action for player {}: {:?}",
                                    player_id,
                                    e
                                );
                                let _ = tx.send(warp::ws::Message::text(
                                    serde_json::json!({ "error": e.to_string() }).to_string(),
                                ));
                            }
                            Ok(_) => {
                                drop(game_guard);
                                broadcast_state(&game, &clients).await; // maybe not needed
                            }
                        }
                    } else {
                        log::warn!("Failed to deserialize message as PlayerAction: {:?}", text);
                    }
                } else {
                    log::warn!("Failed to convert WebSocket message to string: {:?}", msg);
                }
            }
            Err(e) => {
                eprintln!("WebSocket error: for {} {}", player_id, e);
                break;
            }
        }
    }

    // Clean up when connection closes, maybe it could be defered
    clients.write().await.remove(&player_id);
    let mut game_guard = game.lock().await;
    game_guard.remove_player(player_id);
    drop(game_guard);
    broadcast_state(&game, &clients).await;
}
async fn broadcast_state(game: &Game, clients: &Clients) {
    let game_guard = game.lock().await;
    for (id, tx) in clients.read().await.iter() {
        let state = game_guard.to_view(Some(*id));
        if let Ok(json) = serde_json::to_string(&state) {
            let _ = tx.send(Message::text(json));
        }
    }
}

async fn game_loop(game: Game, clients: Clients) {
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(500));

    loop {
        interval.tick().await;
        let mut game_guard = game.lock().await;
        let mut state_changed = false;

        match game_guard.phase {
            Phase::Waiting => {
                if !game_guard.started
                    && game_guard.players.iter().flatten().count()
                        >= blackjack::MINIMUM_PLAYERS_TO_START
                {
                    log::info!("Starting game.");
                    game_guard.started = true;
                    game_guard.start_round();
                    state_changed = true;
                }
            }
            Phase::Betting => {
                if game_guard.started && game_guard.players.iter().flatten().any(|_| true) {
                    let all_eligible_players_have_bet = game_guard
                        .players
                        .iter()
                        .flatten()
                        // maybe remove players who has not enough money to bet
                        .filter(|p| p.money >= blackjack::MINIMUM_BET)
                        .all(|p| p.bet.is_some());

                    if all_eligible_players_have_bet {
                        game_guard.deal_initial_cards();
                        state_changed = true;
                    }
                } else if game_guard.started && game_guard.players.iter().flatten().count() == 0 {
                    // all players disconnected
                    *game_guard = GameState::new();
                    state_changed = true;
                }
            }
            Phase::PlayerTurns => {
                // what happens if players exists but none bet?

                if game_guard.current_player_turn().is_none() {
                    game_guard.phase = Phase::DealerTurn;
                    state_changed = true;
                }
            }
            Phase::DealerTurn => {
                game_guard.dealer_turn();
                state_changed = true;
            }
            Phase::Compare => {
                game_guard.compare_hands();
                state_changed = true;
            }
            Phase::EndRound => {
                // this got to complicated...
                if let Some(end_time_initiated) = game_guard.round_end_start_time {
                    if tokio::time::Instant::now()
                        >= end_time_initiated
                            + std::time::Duration::from_secs(
                                blackjack::ROUND_END_DELAY_SECONDS as u64,
                            )
                    {
                        game_guard.start_round();
                        state_changed = true;
                    }
                } else {
                    game_guard.start_round();
                    state_changed = true;
                }
            }
        }

        drop(game_guard);

        if state_changed {
            broadcast_state(&game, &clients).await;
        }
    }
}

#[tokio::main]
async fn main() {
    dotenv().unwrap();

    env_logger::init_from_env(env_logger::Env::new().default_filter_or("info"));
    let address = env::var("ADDRESS").unwrap_or("127.0.0.1".to_owned());
    let port = env::var("PORT").unwrap_or("8080".to_owned());

    log::info!("starting http server at http://{}:{}", address, port);
    // should maybe use env var for where the templates should be
    //let tera = Tera::new("templates/**/*").unwrap();

    let game = Arc::new(Mutex::new(blackjack::GameState::new()));
    let clients = Arc::new(RwLock::new(HashMap::new()));
    let game_loop_game = game.clone();
    let game_loop_clients = clients.clone();

    tokio::spawn(async move {
        game_loop(game_loop_game, game_loop_clients).await;
    });

    let ws_route = warp::path("ws")
        .and(warp::ws()) // ws upgrade handshake
        .and(warp::any().map(move || game.clone()))
        .and(warp::any().map(move || clients.clone()))
        .map(|ws: warp::ws::Ws, game, players| {
            ws.on_upgrade(move |socket| handle_connection(socket, game, players))
        });

    let static_files = warp::path("static")
        .and(warp::fs::dir("./static"))
        .or(warp::path::end().and(warp::fs::file("./static/index.html")));

    let routes = static_files.or(ws_route);
    let socket_address: std::net::SocketAddr = format!("{}:{}", address, port).parse().unwrap();

    warp::serve(routes).run(socket_address).await;
}
