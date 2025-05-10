mod blackjack;
use blackjack::GameState;
use blackjack::Suit;

use dotenvy::dotenv;
use futures_util::SinkExt;
use futures_util::{FutureExt, StreamExt};
use std::collections::HashMap;
use std::env;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::sync::broadcast;
use warp::{Filter, Reply};

type Clients = Arc<Mutex<HashMap<usize, broadcast::Sender<String>>>>;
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
    let (mut ws_tx, mut ws_rx) = ws.split();
    let mut player_id = None;
    let mut rx = None;

    // Handle incoming messages

    while let Some(result) = ws_rx.next().await {
        match result {
            Ok(msg) => {
                if let Ok(text) = msg.to_str() {
                    if let Ok(action) = serde_json::from_str::<PlayerAction>(text) {
                        match action {
                            PlayerAction::Join => {
                                let mut game = game.lock().await;
                                let id = game.add_player();
                                player_id = Some(id);

                                // Create a channel for this player
                                let (tx, player_rx) = broadcast::channel(100);
                                clients.lock().await.insert(id, tx);
                                rx = Some(player_rx);

                                // Send initial state
                                let state = game.to_view(Some(id));
                                if let Ok(json) = serde_json::to_string(&state) {
                                    let _ = ws_tx.send(warp::ws::Message::text(json)).await;
                                } else {
                                    log::warn!(
                                        "Failed to serialize game state to JSON for player {}: {:?}",
                                        id,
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
                            _ => {
                                if let Some(id) = player_id {
                                    let mut game = game.lock().await;
                                    if let Err(e) = game.handle_action(id, action.clone()) {
                                        log::warn!(
                                            "Error handling player action for player {}: {:?}",
                                            id,
                                            e
                                        );
                                        let _ = ws_tx
                                            .send(warp::ws::Message::text(
                                                serde_json::json!({ "error": e.to_string() })
                                                    .to_string(), // Convert error to string for JSON
                                            ))
                                            .await;
                                    } else {
                                        // Check if we need to progress game phase
                                        match game.phase {
                                            Phase::Betting => {
                                                if game
                                                    .players
                                                    .iter()
                                                    .flatten()
                                                    .all(|p| p.bet.is_some())
                                                // TODO what about the players that have no money to bet
                                                // and also we should ask the players one after the
                                                // other in turn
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
                                                tokio::time::sleep(std::time::Duration::from_secs(
                                                    3,
                                                ))
                                                .await;
                                                game.start_round();
                                            }
                                            _ => {}
                                        }
                                        broadcast_state(&game, &clients).await;
                                    }
                                } else {
                                    log::warn!(
                                        "Received player action before player ID was assigned: {:?}",
                                        action
                                    );
                                }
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
                eprintln!("WebSocket error: {}", e);
                break;
            }
        }
    }

    // Clean up when connection closes
    if let Some(id) = player_id {
        clients.lock().await.remove(&id);
        let mut game = game.lock().await;
        game.remove_player(id);
        //if let Some(player) = game.players.iter_mut().find(|p| p.id == id) {
        //   player.connected = false;
        //}
        broadcast_state(&game, &clients).await;
    }
}
async fn broadcast_state(game: &GameState, clients: &Clients) {
    let players = clients.lock().await;
    for (id, tx) in players.iter() {
        let state = game.to_view(Some(*id));
        if let Ok(json) = serde_json::to_string(&state) {
            let _ = tx.send(json);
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
    let clients = Arc::new(Mutex::new(HashMap::new()));

    let ws_route = warp::path("ws")
        .and(warp::ws()) // ws upgrade
        .and(warp::any().map(move || game.clone()))
        .and(warp::any().map(move || clients.clone()))
        .map(|ws: warp::ws::Ws, game, players| {
            ws.on_upgrade(move |socket| handle_connection(socket, game, players))
        });

    let socket_address: std::net::SocketAddr = format!("{}:{}", address, port).parse().unwrap();

    warp::serve(ws_route).run(socket_address).await;
}
