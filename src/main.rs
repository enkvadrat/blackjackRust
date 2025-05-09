use actix_web::{App, Error, HttpRequest, HttpResponse, HttpServer, rt, web};
use actix_ws::AggregatedMessage;
use futures_util::StreamExt as _;

mod blackjack;

use blackjack::Suit;
use dotenvy::dotenv;
use serde::Serialize;
use std::collections::HashMap;
use std::env;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
const CLIENT_TIMEOUT: Duration = Duration::from_secs(10);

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

type GameState = Arc<Mutex<blackjack::GameState>>;

struct WsSession {
    id: usize,
    hb: Instant,
    game: GameState,
    player_id: Option<usize>,
}
impl WsSession {
    fn new(game: GameState) -> Self {
        Self {
            id: 0, // will be set when joined
            hb: Instant::now(),
            game,
            player_id: None,
        }
    }
    fn heartbeat(&self, ctx: &mut ws::WebsocketContext<Self>) {
        ctx.run_interval(HEARTBEAT_INTERVAL, |act, ctx| {
            if Instant::now().duration_since(act.hb) > CLIENT_TIMEOUT {
                log::info!("Client heartbeat failed, disconnecting!");
                ctx.stop();
                return;
            }

            ctx.ping(b"");
        });
    }
    fn send_state(&self, ctx: &mut ws::WebsocketContext<Self>) {
        let game = self.game.lock().unwrap();
        let state = game.to_view(self.player_id);
        ctx.text(state);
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

//type Clients =  Arc<Mutex<HashMap<usize, actix_ws::Sender<String>>>>

//struct GameManager {
//    game_state: ,
//    clients: Arc<Mutex>
//}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    dotenv().unwrap();

    env_logger::init_from_env(env_logger::Env::new().default_filter_or("info"));
    let address = env::var("ADDRESS").unwrap_or("127.0.0.1".to_owned());
    let port = env::var("PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(8080);

    log::info!("starting http server at http://{}:{}", address, port);
    // should maybe use env var for where the templates should be
    let tera = Tera::new("templates/**/*").unwrap();

    let game_state = Arc::new(Mutex::new(blackjack::GameState::new()));
    HttpServer::new(move || {
        App::new()
            .service(index)
            .app_data(web::Data::new(tera.clone()))
            .app_data(web::Data::new(game_state.clone()))
            .route("/echo", web::get().to(echo))
    })
    .bind((address, port))?
    .run()
    .await
}
