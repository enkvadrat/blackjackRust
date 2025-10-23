use blackjack::{CardView, GameStateView, HandValue, Phase, PlayerAction, PlayerView};
use eframe::{NativeOptions, egui};
use egui::{Color32, RichText};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_tungstenite::{connect_async, tungstenite::protocol::Message};

struct BlackjackClient {
    server_address: String,
    game_state: Option<GameStateView>,
    player_id: Option<usize>,
    bet_amount: String,
    connection_error: Option<String>,
    ui_sender: UnboundedSender<UiMessage>,
    ui_receiver: UnboundedReceiver<UiMessage>,
    ws_sender: Option<UnboundedSender<PlayerAction>>,
    is_connecting: bool,
}
use egui::ImageSource;
use egui::include_image;

// for testing
const IMAGE: ImageSource = include_image!("../../assets/cards/7-H.png");

enum UiMessage {
    GameStateUpdate(GameStateView),
    ConnectionError(String),
    WsSender(UnboundedSender<PlayerAction>),
}

impl Default for BlackjackClient {
    fn default() -> Self {
        let (ui_sender, ui_receiver) = unbounded_channel();

        Self {
            server_address: "ws://127.0.0.1:8080/ws".to_string(),
            game_state: None,
            player_id: None,
            bet_amount: String::new(),
            connection_error: None,
            ui_sender,
            ui_receiver,
            ws_sender: None,
            is_connecting: false,
        }
    }
}

impl BlackjackClient {
    fn connect(&mut self) {
        if self.is_connecting {
            return;
        }

        self.is_connecting = true;
        self.connection_error = None;
        self.game_state = None;
        self.player_id = None;
        self.ws_sender = None;

        let server_address = self.server_address.clone();
        let ui_sender = self.ui_sender.clone();

        tokio::spawn(async move {
            match connect_to_websocket(&server_address, ui_sender).await {
                Ok(_) => log::info!("WebSocket task finished"),
                Err(e) => log::error!("WebSocket task failed: {}", e),
            }
        });
    }

    fn disconnect(&mut self) {
        self.ws_sender = None;
        self.game_state = None;
        self.player_id = None;
    }

    fn send_action(&self, action: PlayerAction) {
        if let Some(sender) = &self.ws_sender {
            if let Err(e) = sender.send(action) {
                log::error!("Failed to send action: {}", e);
            }
        }
    }

    fn try_recv_message(&mut self) -> Option<UiMessage> {
        match self.ui_receiver.try_recv() {
            Ok(msg) => Some(msg),
            Err(e) if e == tokio::sync::mpsc::error::TryRecvError::Empty => None,
            Err(e) => {
                log::error!("Error receiving message: {}", e);
                None
            }
        }
    }

    fn display_card(&self, ui: &mut egui::Ui, card: &CardView) {
        // TODO use different images for different cards...
        ui.image(IMAGE);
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

async fn connect_to_websocket(
    server_address: &str,
    ui_sender: UnboundedSender<UiMessage>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (ws_stream, _) = connect_async(server_address).await?;
    let (mut ws_sender, mut ws_receiver) = ws_stream.split();

    let (action_sender, mut action_receiver) = unbounded_channel::<PlayerAction>();

    // Send the action sender back to the UI thread
    ui_sender.send(UiMessage::WsSender(action_sender))?;

    // Spawn task for receiving messages from server
    tokio::spawn({
        let ui_sender = ui_sender.clone();
        async move {
            while let Some(msg) = ws_receiver.next().await {
                match msg {
                    Ok(Message::Text(text)) => {
                        if let Ok(game_state) = serde_json::from_str::<GameStateView>(&text) {
                            ui_sender
                                .send(UiMessage::GameStateUpdate(game_state))
                                .unwrap();
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        ui_sender
                            .send(UiMessage::ConnectionError(e.to_string()))
                            .unwrap();
                        break;
                    }
                }
            }
        }
    });

    // Spawn task for sending actions to server
    tokio::spawn(async move {
        while let Some(action) = action_receiver.recv().await {
            let json = serde_json::to_string(&action).unwrap();
            if let Err(e) = ws_sender.send(Message::Text(json.into())).await {
                log::error!("Failed to send message: {}", e);
            }
        }
    });

    Ok(())
}

impl eframe::App for BlackjackClient {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Process incoming messages from WebSocket
        while let Some(msg) = self.try_recv_message() {
            match msg {
                UiMessage::GameStateUpdate(state) => {
                    self.game_state = Some(state);
                    self.player_id = self.game_state.as_ref().and_then(|s| s.your_id);
                    self.connection_error = None;
                    self.is_connecting = false;
                }
                UiMessage::ConnectionError(err) => {
                    self.connection_error = Some(err);
                    self.game_state = None;
                    self.player_id = None;
                    self.is_connecting = false;
                }
                UiMessage::WsSender(sender) => {
                    self.ws_sender = Some(sender);
                    self.is_connecting = false;
                }
            }
        }

        ////// UI //////////////////////////////
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Blackjack Client");

            ui.horizontal(|ui| {
                if self.is_connecting {
                    ui.spinner();
                } else if self.ws_sender.is_some() {
                    if ui.button("Disconnect").clicked() {
                        self.disconnect();
                    }
                } else if ui.button("Connect").clicked() {
                    self.connect();
                }
            });

            if let Some(err) = &self.connection_error {
                ui.colored_label(Color32::RED, err);
            }

            if self.ws_sender.is_none() && !self.is_connecting {
                return;
            }

            if self.is_connecting {
                ui.label("Connecting...");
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
                    ui.label(format!(
                        "Your Hand Value: {}",
                        match state.your_hand_value {
                            HandValue::Bust => "Bust".to_string(),
                            HandValue::Value(v) => v.to_string(),
                        }
                    ));
                    ui.separator();

                    match state.phase {
                        Phase::Betting => {
                            ui.horizontal(|ui| {
                                ui.label("Bet amount:");
                                ui.text_edit_singleline(&mut self.bet_amount);
                                if ui.button("Place Bet").clicked()
                                //|| self.bet_amount.contains("\n")
                                {
                                    if let Ok(amount) = self.bet_amount.parse::<u32>() {
                                        self.bet_amount.clear();
                                        self.send_action(PlayerAction::PlaceBet { amount });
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
use dotenvy::dotenv;
use std::env;

#[tokio::main]
async fn main() -> eframe::Result<()> {
    dotenv().unwrap();
    env_logger::init_from_env(env_logger::Env::new().default_filter_or("info"));

    let address = env::var("ADDRESS").unwrap_or("127.0.0.1".to_owned());
    let port = env::var("PORT").unwrap_or("8080".to_owned());

    let native_options = NativeOptions::default();
    let mut client = BlackjackClient::default();
    client.server_address = format!("ws://{address}:{port}/ws");
    client.connect();
    eframe::run_native(
        "Blackjack Client",
        native_options,
        Box::new(|cc| Ok(Box::new(setup(cc, client)))),
    )
}
// probably could be simplified
fn setup(cc: &eframe::CreationContext<'_>, client: BlackjackClient) -> BlackjackClient {
    let ctx = &cc.egui_ctx;
    egui_extras::install_image_loaders(ctx);
    client
}
