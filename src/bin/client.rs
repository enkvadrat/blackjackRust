use eframe::{NativeOptions, egui};

use egui::{Color32, RichText, Vec2};
use futures_util::{
    SinkExt, StreamExt,
    stream::{SplitSink, SplitStream},
};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use tokio::runtime::Runtime;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async, tungstenite::protocol::Message,
};

//use std::rc::Rc;
use std::sync::Arc;
use tokio::net::TcpStream;
use tokio::sync::Mutex;

use blackjack::{CardView, GameStateView, Phase, PlayerAction, PlayerView};

struct BlackjackClient {
    server_address: String,
    game_state: Option<GameStateView>,
    player_id: Option<usize>,
    ws_tx: Option<Arc<Mutex<WebSocketStream<MaybeTlsStream<TcpStream>>>>>,
    ws_rx: Option<SplitStream<tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>>>,
    message_receiver: Receiver<String>,
    message_sender: Sender<String>,
    bet_amount: String,
    connection_error: Option<String>,
}

impl Default for BlackjackClient {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            server_address: "ws://127.0.0.1:8080/ws".to_string(), 
            game_state: None,
            player_id: None,
            ws_tx: None,
            ws_rx: None,
            message_receiver: receiver,
            message_sender: sender,
            bet_amount: String::new(),
            connection_error: None,
        }
    }
}

impl BlackjackClient {
    fn connect(&mut self) {
        let addr = self.server_address.clone();
        let sender = self.message_sender.clone();
        thread::spawn(move || {
            let rt = Runtime::new().unwrap();
            rt.block_on(async {
                match connect_async(addr).await {
                    Ok((ws_stream, _)) => {
                        log::info!("Connected to WebSocket server");
                        let (tx, mut rx) = ws_stream.split();
                        self.ws_tx = Some(Arc::new(Mutex::new(tx)));

                        let sender_clone = sender.clone();
                        tokio::spawn(async move {
                            while let Some(msg) = rx.next().await {
                                match msg {
                                    Ok(msg) => {
                                        if let Ok(text) = msg.to_text() {
                                            if sender_clone.send(text.to_string()).is_err() {
                                                log::error!("Failed to send message to UI thread");
                                                break;
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        log::error!("WebSocket error: {}", e);
                                        break;
                                    }
                                }
                            }
                            log::info!("WebSocket receive loop finished");
                        });
                        loop {
                            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        }
                    }
                    Err(e) => {
                        log::error!("Failed to connect to WebSocket server: {}", e);
                        let _ = sender.send(format!("Connection error: {}", e));
                    }
                }
            });
        });
    }

    fn send_action(&mut self, action: PlayerAction) {
        if let Some(tx) = &mut self.ws_tx {
            let json_action = serde_json::to_string(&action).unwrap();
            let msg = Message::Text(json_action.into());
            let tx_clone = tx.clone();
            tokio::spawn(async move {
                let mut tx_guard = tx_clone.lock().await;
                if let Err(e) = tx_guard.send(msg).await {
                    log::error!("Failed to send message: {}", e);
                } else {
                    log::debug!("Sent action");
                }
            });
        } else {
            // WARN THIS SEEMS TO BE THE CASE EVERY TIME SINCE WE NEVER assing ws_tx
            log::warn!("Not connected to the server.");
        }
    }

    fn display_card(&self, ui: &mut egui::Ui, card: &CardView) {
        ui.label(RichText::new(format!("{} {}", card.rank, card.suit)).size(20.0));
    }

    fn display_hand(&self, ui: &mut egui::Ui, cards: &[CardView], label: &str) {
        ui.horizontal(|ui| {
            ui.label(label);
            for card in cards {
                self.display_card(ui, card);
            }
        });
    }

    fn display_player(&self, ui: &mut egui::Ui, player: &PlayerView, is_you: bool) {
        ui.group(|ui| {
            let name = if is_you {
                "You".to_string()
            } else {
                format!("Player {}", player.id)
            };
            ui.label(RichText::new(name).strong());
            self.display_hand(ui, &player.cards, "Hand:");
            ui.label(format!("Money: {}", player.money));
            if let Some(bet) = player.bet {
                ui.label(format!("Bet: {}", bet));
            }
            if player.standing {
                ui.label("Standing");
            }
            if player.busted {
                ui.label("Busted");
            }
        });
    }
}

impl eframe::App for BlackjackClient {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint(); // Continuously repaint

        // Process incoming messages from the WebSocket thread
        while let Ok(msg) = self.message_receiver.try_recv() {
            if msg.starts_with("Connection error:") {
                self.connection_error = Some(msg);
                self.game_state = None;
                self.player_id = None;
                self.ws_tx = None;
                self.ws_rx = None;
            } else if let Ok(game_state) = serde_json::from_str::<GameStateView>(&msg) {
                self.game_state = Some(game_state);
                self.player_id = self.game_state.as_ref().and_then(|s| s.your_id);
                self.connection_error = None;
            } else {
                log::warn!("Received unparsable message: {}", msg);
            }
        }
        // draw

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Blackjack Client");

            if let Some(err) = &self.connection_error {
                ui.colored_label(Color32::RED, err);
                if ui.button("Reconnect").clicked() {
                    self.connect();
                    self.connection_error = None;
                }
                return;
            }

            if self.game_state.is_none() {
                ui.label("Connecting to server...");
                return;
            }

            if let Some(state) = &self.game_state {
                ui.label(format!("Round: {}", state.number_of_rounds));
                ui.label(format!("Phase: {:?}", state.phase));

                if let Some(id) = state.your_id {
                    ui.label(format!("Your ID: {}", id));
                }

                ui.separator();

                self.display_hand(ui, &state.dealer, "Dealer:");
                ui.separator();

                ui.label("Players:");
                for player in &state.players {
                    let is_you = state.your_id.map_or(false, |your_id| your_id == player.id);
                    self.display_player(ui, player, is_you);
                }
                ui.separator();

                if let Some(your_cards) = state.your_id.map(|_| &state.your_cards) {
                    self.display_hand(ui, your_cards, "Your Hand:");
                    ui.label(format!("Your Hand Value: {:?}", state.your_hand_value));
                    ui.separator();

                    match state.phase {
                        Phase::Betting => {
                            ui.horizontal(|ui| {
                                ui.label("Bet amount:");
                                ui.text_edit_singleline(&mut self.bet_amount);
                                if ui.button("Place Bet").clicked() {
                                    if let Ok(amount) = self.bet_amount.parse::<u32>() {
                                        log::warn!("WHY??");
                                        self.bet_amount.clear();
                                        self.send_action(PlayerAction::PlaceBet { amount });
                                        log::debug!("Sent ${}", amount);
                                        log::warn!("2");
                                    } else {
                                        log::warn!("Failed to parse bet");
                                    }
                                }
                            });
                        }
                        Phase::PlayerTurns => {
                            if state.current_player_turn == state.your_id {
                                ui.horizontal(|ui| {
                                    if ui.button("Hit").clicked() {
                                        self.send_action(PlayerAction::Hit);
                                    }
                                    if ui.button("Stand").clicked() {
                                        self.send_action(PlayerAction::Stand);
                                    }
                                });
                            } else {
                                ui.label("Waiting for your turn...");
                            }
                        }
                        Phase::DealerTurn => {
                            ui.label("Dealer's turn...");
                        }
                        Phase::Compare => {
                            ui.label("Comparing hands...");
                        }
                        Phase::EndRound => {
                            ui.label("Round ended. Waiting for next round...");
                        }
                        Phase::Waiting => {
                            ui.label("Waiting for more players to start...");
                        }
                    }
                }
            }
        });
    }
}

fn main() -> eframe::Result<()> {
    env_logger::init();

    let native_options = NativeOptions::default();
    eframe::run_native(
        "Blackjack Client",
        native_options,
        Box::new(|_cc| {
            let mut client = BlackjackClient::default();
            client.connect();
            Ok(Box::new(client))
        }),
    )
}
