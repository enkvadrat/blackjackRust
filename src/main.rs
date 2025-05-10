mod blackjack;
use blackjack::GameState;
use blackjack::Suit;

use dotenvy::dotenv;
use futures_util::SinkExt;
use futures_util::{FutureExt, StreamExt, TryFutureExt};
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
    log::info!("Client connected");
    let player_id = NEXT_USER_ID.fetch_add(1, Ordering::Relaxed);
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
    {
        let mut game = game.lock().await;
        game.add_player(player_id);

        // Send initial state
        let state = game.to_view(Some(player_id));
        if let Ok(json) = serde_json::to_string(&state) {
            let _ = tx.send(warp::ws::Message::text(json));
        } else {
            log::warn!(
                "Failed to serialize game state to JSON for player {}: {:?}",
                player_id,
                state
            );
        }

        // Start game if enough players
        if game.players.iter().flatten().count() >= 2 && !game.started {
            log::info!("Game started");
            game.started = true;
            game.start_round();
            broadcast_state(&game, &clients).await;
        }
    }
    // Handle incoming messages

    while let Some(result) = ws_rx.next().await {
        match result {
            Ok(msg) => {
                if let Ok(text) = msg.to_str() {
                    if let Ok(action) = serde_json::from_str::<PlayerAction>(text) {
                        let mut game = game.lock().await;
                        if let Err(e) = game.handle_action(player_id, action.clone()) {
                            log::warn!(
                                "Error handling player action for player {}: {:?}",
                                player_id,
                                e
                            );
                            let _ = tx.send(warp::ws::Message::text(
                                serde_json::json!({ "error": e.to_string() }).to_string(), // Convert error to string for JSON
                            ));
                        } else {
                            // Check if we need to progress game phase
                            // Instead there should be a method on the gamestate
                            // where we will act on the current phase after a time delay...
                            // all broadcasts should not be initiated by a client
                            match game.phase {
                                Phase::Betting => {
                                    if game.players.iter().flatten().all(|p| p.bet.is_some())
                                    // TODO what about the players that have no money to bet
                                    {
                                        game.deal_initial_cards();
                                    }
                                }
                                Phase::DealerTurn => {
                                    game.dealer_turn();
                                }
                                Phase::Compare => {
                                    game.compare_hands();
                                }
                                Phase::EndRound => {
                                    // Wait a bit before next round
                                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                                    game.start_round();
                                }
                                _ => {}
                            }
                            broadcast_state(&game, &clients).await;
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

    // Clean up when connection closes
    //this should probably be a function
    clients.write().await.remove(&player_id);
    let mut game = game.lock().await;
    game.remove_player(player_id);
    broadcast_state(&game, &clients).await;
}
async fn broadcast_state(game: &GameState, clients: &Clients) {
    for (id, tx) in clients.read().await.iter() {
        let state = game.to_view(Some(*id));
        if let Ok(json) = serde_json::to_string(&state) {
            let _ = tx.send(Message::text(json));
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

    let ws_route = warp::path("ws")
        .and(warp::ws()) // ws upgrade handshake
        .and(warp::any().map(move || game.clone()))
        .and(warp::any().map(move || clients.clone()))
        .map(|ws: warp::ws::Ws, game, players| {
            ws.on_upgrade(move |socket| handle_connection(socket, game, players))
        });

    let socket_address: std::net::SocketAddr = format!("{}:{}", address, port).parse().unwrap();

    warp::serve(ws_route).run(socket_address).await;
}
