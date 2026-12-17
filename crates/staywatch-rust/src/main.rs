use anyhow::{anyhow, bail, ensure, Context, Result};
use chrono::{DateTime, Duration as CDuration, FixedOffset, NaiveDate, Utc};
use reqwest::{blocking::Client, Url};
use rusqlite::{params, Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};
use tiny_http::{Header, Method, Response, Server, StatusCode};

const MAX_BYTES: u64 = 2_000_000;
const MAX_QUOTES: usize = 5000;
const ADDRESS: &str = "127.0.0.1:8765";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Feed {
    name: String,
    url: String,
    #[serde(default)]
    retain_quotes: bool,
    #[serde(default)]
    token_env: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    destination: String,
    checkin: Option<String>,
    checkout: Option<String>,
    adults: u32,
    nights: u32,
    threshold_nightly_cents: u64,
    interval_minutes: u64,
    max_age_minutes: i64,
    feeds: Vec<Feed>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            destination: "Sunshine Coast, Queensland, Australia".into(),
            checkin: None,
            checkout: None,
            adults: 1,
            nights: 3,
            threshold_nightly_cents: 15000,
            interval_minutes: 30,
            max_age_minutes: 60,
            feeds: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Scope {
    destination: String,
    checkin: String,
    checkout: String,
    adults: u32,
    currency: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Quote {
    #[serde(flatten)]
    scope: Scope,
    property: String,
    total: String,
    available: bool,
    includes_all_mandatory_fees: bool,
    url: String,
    observed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    source: String,
    total_cents: u64,
    observed: i64,
    quote: Quote,
}

#[derive(Debug, Serialize)]
struct View {
    scope: Scope,
    nights: u64,
    threshold_nightly_cents: u64,
    feed_count: usize,
    quotes: Vec<Record>,
    health: Vec<Value>,
    manual_links: BTreeMap<String, String>,
}

fn root() -> Result<PathBuf> {
    let p = match env::var_os("STAYWATCH_HOME") {
        Some(v) => PathBuf::from(v),
        None => PathBuf::from(env::var("HOME")?).join(".staywatch-rust"),
    };
    fs::create_dir_all(&p)?;
    Ok(p)
}

fn config_path() -> Result<PathBuf> {
    Ok(root()?.join("config.json"))
}

fn timestamp() -> i64 {
    Utc::now().timestamp()
}

fn aest() -> String {
    Utc::now()
        .with_timezone(&FixedOffset::east_opt(36000).unwrap())
        .format("%Y-%m-%d %H:%M:%S AEST")
        .to_string()
}

fn clean(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 500
        && !s.chars().any(char::is_control)
}

fn secure_url(s: &str) -> Result<Url> {
    ensure!(clean(s), "invalid URL text");
    let u = Url::parse(s)?;
    ensure!(
        u.scheme() == "https"
            && u.host_str().is_some()
            && u.username().is_empty()
            && u.password().is_none(),
        "HTTPS URL without embedded credentials required"
    );
    Ok(u)
}

fn cents(s: &str) -> Result<u64> {
    let (whole, fraction) = s.split_once('.').unwrap_or((s, ""));
    ensure!(
        !whole.is_empty()
            && whole.bytes().all(|b| b.is_ascii_digit())
            && fraction.len() <= 2
            && fraction.bytes().all(|b| b.is_ascii_digit()),
        "invalid monetary amount"
    );

    let major: u64 = whole.parse()?;
    let minor = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<u64>()? * 10,
        _ => fraction.parse::<u64>()?,
    };

    let total = major
        .checked_mul(100)
        .and_then(|n| n.checked_add(minor))
        .context("monetary overflow")?;

    ensure!(total > 0 && total <= 100_000_000, "amount out of range");
    Ok(total)
}

fn money(c: u64) -> String {
    format!("${}.{:02}", c / 100, c % 100)
}

fn nightly(total: u64, nights: u64) -> u64 {
    (total + nights / 2) / nights
}

impl Config {
    fn scope(&self) -> Result<(Scope, u64)> {
        let today = Utc::now()
            .with_timezone(&FixedOffset::east_opt(36000).unwrap())
            .date_naive();

        let (start, end) = match (&self.checkin, &self.checkout) {
            (Some(a), Some(b)) => (
                NaiveDate::parse_from_str(a, "%Y-%m-%d")?,
                NaiveDate::parse_from_str(b, "%Y-%m-%d")?,
            ),
            (None, None) => {
                ensure!((1..=365).contains(&self.nights), "invalid nights");
                let a = today + CDuration::days(1);
                (a, a + CDuration::days(self.nights as i64))
            }
            _ => bail!("set both checkin and checkout, or neither"),
        };

        let nights = (end - start).num_days();

        ensure!(start >= today, "check-in is in the past");
        ensure!((1..=365).contains(&nights), "invalid stay duration");
        ensure!(clean(&self.destination), "invalid destination");
        ensure!((1..=20).contains(&self.adults), "invalid guest count");
        ensure!(
            (1..=100_000_000).contains(&self.threshold_nightly_cents),
            "invalid threshold"
        );
        ensure!(
            (5..=1440).contains(&self.interval_minutes),
            "invalid interval"
        );
        ensure!(
            (1..=1440).contains(&self.max_age_minutes),
            "invalid maximum quote age"
        );

        let mut names = HashSet::new();

        for f in &self.feeds {
            ensure!(clean(&f.name), "invalid feed name");
            ensure!(names.insert(&f.name), "duplicate feed name");
            ensure!(f.retain_quotes, "feed retention permission required");
            secure_url(&f.url)?;
        }

        Ok((
            Scope {
                destination: self.destination.clone(),
                checkin: start.to_string(),
                checkout: end.to_string(),
                adults: self.adults,
                currency: "AUD".into(),
            },
            nights as u64,
        ))
    }
}

fn initialise() -> Result<()> {
    let p = config_path()?;

    match OpenOptions::new().write(true).create_new(true).open(&p) {
        Ok(mut f) => {
            f.write_all(&serde_json::to_vec_pretty(&Config::default())?)?;
            f.sync_all()?;
            println!("Configuration created: {}", p.display());
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            println!("Existing configuration preserved: {}", p.display());
        }
        Err(e) => return Err(e.into()),
    }

    Ok(())
}

fn config() -> Result<Config> {
    let c: Config = serde_json::from_slice(&fs::read(config_path()?)?)?;
    c.scope()?;
    Ok(c)
}

fn scope_key(s: &Scope) -> Result<String> {
    Ok(serde_json::to_string(s)?)
}

fn schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS history (
            source TEXT NOT NULL,
            scope TEXT NOT NULL,
            payload TEXT NOT NULL,
            first_seen INTEGER NOT NULL,
            UNIQUE(source, scope, payload)
        );

        CREATE TABLE IF NOT EXISTS current_batches (
            source TEXT NOT NULL,
            scope TEXT NOT NULL,
            status TEXT NOT NULL,
            detail TEXT NOT NULL,
            checked INTEGER NOT NULL,
            payload TEXT NOT NULL,
            PRIMARY KEY(source, scope)
        );

        CREATE TABLE IF NOT EXISTS alerts (
            scope TEXT NOT NULL,
            threshold INTEGER NOT NULL,
            channel TEXT NOT NULL,
            total INTEGER NOT NULL,
            sent INTEGER NOT NULL,
            UNIQUE(scope, threshold, channel, total)
        );

        CREATE INDEX IF NOT EXISTS history_scope_idx
        ON history(scope, first_seen);
        ",
    )?;
    Ok(())
}

fn database() -> Result<Connection> {
    let db = Connection::open(root()?.join("history.sqlite3"))?;
    db.busy_timeout(Duration::from_secs(30))?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
    schema(&db)?;
    Ok(db)
}

fn validate(v: Value, s: &Scope, age: i64, source: &str) -> Result<Record> {
    let q: Quote = serde_json::from_value(v)?;

    ensure!(&q.scope == s, "destination, date, guest or currency mismatch");
    ensure!(clean(&q.property), "invalid property name");
    ensure!(q.available, "availability not established");
    ensure!(q.includes_all_mandatory_fees, "mandatory fees not established");

    secure_url(&q.url)?;

    let observed = DateTime::parse_from_rfc3339(&q.observed_at)?.timestamp();
    let elapsed = timestamp() - observed;

    ensure!(elapsed >= -60 && elapsed <= age * 60, "stale or future quote");

    Ok(Record {
        source: source.into(),
        total_cents: cents(&q.total)?,
        observed,
        quote: q,
    })
}

fn store_batch(
    db: &mut Connection,
    scope: &Scope,
    source: &str,
    status: &str,
    detail: &str,
    records: &[Record],
) -> Result<()> {
    let key = scope_key(scope)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let checked = timestamp();

    for r in records {
        tx.execute(
            "INSERT OR IGNORE INTO history
             (source,scope,payload,first_seen)
             VALUES (?1,?2,?3,?4)",
            params![source, key, serde_json::to_string(r)?, checked],
        )?;
    }

    tx.execute(
        "INSERT OR REPLACE INTO current_batches
         (source,scope,status,detail,checked,payload)
         VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            source,
            key,
            status,
            detail,
            checked,
            serde_json::to_string(records)?
        ],
    )?;

    tx.commit()?;
    Ok(())
}

fn ingest(
    db: &mut Connection,
    c: &Config,
    scope: &Scope,
    source: &str,
    values: Vec<Value>,
) -> Result<usize> {
    let mut records = Vec::new();
    let mut rejected = 0;
    let mut first_error = String::new();

    for v in values {
        match validate(v, scope, c.max_age_minutes, source) {
            Ok(r) => records.push(r),
            Err(e) => {
                rejected += 1;
                if first_error.is_empty() {
                    first_error = e.to_string();
                }
            }
        }
    }

    records.sort_by(|a, b| {
        a.quote.property.cmp(&b.quote.property)
            .then(a.quote.url.cmp(&b.quote.url))
            .then(b.observed.cmp(&a.observed))
            .then(b.total_cents.cmp(&a.total_cents))
    });

    records.dedup_by(|a, b| {
        a.quote.property == b.quote.property && a.quote.url == b.quote.url
    });

    let status = match (records.is_empty(), rejected) {
        (true, 0) => "EMPTY",
        (true, _) => "REJECTED",
        (false, 0) => "OK",
        (false, _) => "PARTIAL",
    };

    let detail = format!(
        "{} eligible; {} rejected{}",
        records.len(),
        rejected,
        if first_error.is_empty() {
            String::new()
        } else {
            format!("; {}", first_error)
        }
    );

    store_batch(db, scope, source, status, &detail, &records)?;
    Ok(rejected)
}

fn client() -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .use_rustls_tls()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .user_agent("StayWatch/3.0")
        .build()?)
}

fn read_quotes(reader: impl Read) -> Result<Vec<Value>> {
    let mut bytes = Vec::new();
    reader.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "response exceeds byte limit");

    let mut data: Value = serde_json::from_slice(&bytes)?;
    let items = data["quotes"]
        .as_array_mut()
        .context("expected quotes array")?;

    ensure!(items.len() <= MAX_QUOTES, "quote count exceeds safety limit");

    Ok(std::mem::take(items))
}

fn fetch(http: &Client, f: &Feed) -> Result<Vec<Value>> {
    let mut request = http.get(secure_url(&f.url)?);

    if let Some(name) = &f.token_env {
        let token = env::var(name)
            .map_err(|_| anyhow!("required feed credential missing"))?;
        request = request.bearer_auth(token);
    }

    let response = request
        .send()
        .map_err(|_| anyhow!("HTTPS transport failure"))?;

    ensure!(
        response.status().is_success(),
        "HTTP status {}",
        response.status()
    );

    read_quotes(response)
}

fn manual_links(s: &Scope) -> BTreeMap<String, String> {
    let mut links = BTreeMap::new();

    let mut booking = Url::parse(
        "https://www.booking.com/searchresults.en-gb.html"
    ).unwrap();

    booking.query_pairs_mut()
        .append_pair("ss", &s.destination)
        .append_pair("checkin", &s.checkin)
        .append_pair("checkout", &s.checkout)
        .append_pair("group_adults", &s.adults.to_string())
        .append_pair("no_rooms", "1")
        .append_pair("selected_currency", "AUD")
        .append_pair("order", "price");

    let mut airbnb = Url::parse(
        "https://www.airbnb.com.au/s/homes"
    ).unwrap();

    airbnb.query_pairs_mut()
        .append_pair("query", &s.destination)
        .append_pair("checkin", &s.checkin)
        .append_pair("checkout", &s.checkout)
        .append_pair("adults", &s.adults.to_string())
        .append_pair("currency", "AUD");

    links.insert("Booking.com".into(), booking.to_string());
    links.insert("Airbnb".into(), airbnb.to_string());

    links.insert(
        "HotelsCombined (Sunshine Coast)".into(),
        "https://www.hotelscombined.com/Place/Sunshine_Coast.htm?sort=price".into(),
    );

    links.insert(
        "Gumtree".into(),
        "https://www.gumtree.com.au/".into(),
    );

    links
}

fn view(c: &Config) -> Result<View> {
    let (scope, nights) = c.scope()?;
    let db = database()?;
    let key = scope_key(&scope)?;

    let active: HashSet<String> = c.feeds.iter()
        .map(|f| format!("feed:{}", f.name))
        .collect();

    let mut statement = db.prepare(
        "SELECT source,status,detail,checked,payload
         FROM current_batches WHERE scope=?1 ORDER BY source"
    )?;

    let mut rows = statement.query(params![key])?;
    let mut quotes = Vec::<Record>::new();
    let mut health = Vec::new();
    let mut seen = HashSet::new();
    let now = timestamp();

    while let Some(row) = rows.next()? {
        let source: String = row.get(0)?;
        let status: String = row.get(1)?;
        let detail: String = row.get(2)?;
        let checked: i64 = row.get(3)?;
        let payload: String = row.get(4)?;

        if source.starts_with("feed:") && !active.contains(&source) {
            continue;
        }

        seen.insert(source.clone());

        let records: Vec<Record> = serde_json::from_str(&payload)?;

        let mut eligible: Vec<Record> = records.into_iter()
            .filter(|r| {
                let age = now - r.observed;
                age >= -60 && age <= c.max_age_minutes * 60
            })
            .collect();

        let display_status =
            if matches!(status.as_str(), "OK" | "PARTIAL")
                && eligible.is_empty()
            {
                "STALE"
            } else {
                &status
            };

        health.push(json!({
            "source": source,
            "status": display_status,
            "detail": detail,
            "checked": checked
        }));

        if matches!(display_status, "OK" | "PARTIAL") {
            quotes.append(&mut eligible);
        }
    }

    for name in active.difference(&seen) {
        health.push(json!({
            "source": name,
            "status": "PENDING",
            "detail": "No completed polling cycle"
        }));
    }

    quotes.sort_by(|a, b| {
        a.total_cents.cmp(&b.total_cents)
            .then(a.quote.property.cmp(&b.quote.property))
    });

    Ok(View {
        manual_links: manual_links(&scope),
        scope,
        nights,
        threshold_nightly_cents: c.threshold_nightly_cents,
        feed_count: c.feeds.len(),
        quotes,
        health,
    })
}

fn show(v: &View) {
    println!("\n========================================");
    println!(" STAYWATCH 3.0 | {}", aest());
    println!("========================================");
    println!(" {}", v.scope.destination);
    println!(" {} -> {}", v.scope.checkin, v.scope.checkout);
    println!(" {} night(s) | {} adult(s)", v.nights, v.scope.adults);
    println!(" Threshold : AUD {}/night", money(v.threshold_nightly_cents));
    println!(" Feeds     : {}", v.feed_count);
    println!("----------------------------------------");

    if v.feed_count == 0 {
        println!(" LIVE FEEDS: NOT CONFIGURED");
    }

    for h in &v.health {
        println!(
            " {} | {} | {}",
            h["source"].as_str().unwrap_or("UNKNOWN"),
            h["status"].as_str().unwrap_or("UNKNOWN"),
            h["detail"].as_str().unwrap_or("")
        );
    }

    match v.quotes.first() {
        Some(r) => println!(
            " LOWEST : AUD {}/night",
            money(nightly(r.total_cents, v.nights))
        ),
        None => println!(" LOWEST : UNKNOWN"),
    }

    for r in &v.quotes {
        println!(
            "\n {} | AUD {}/night | {} total",
            r.quote.property,
            money(nightly(r.total_cents, v.nights)),
            money(r.total_cents)
        );
        println!(" Source: {}", r.source);
        println!(" URL: {}", r.quote.url);
    }

    println!("----------------------------------------");
    println!(" WEB UI : http://{}", ADDRESS);
    println!("========================================");
}

fn notify(v: &View, http: &Client) -> Result<()> {
    let Some(r) = v.quotes.first() else {
        return Ok(());
    };

    if r.total_cents > v.threshold_nightly_cents * v.nights {
        return Ok(());
    }

    let key = scope_key(&v.scope)?;
    let message = format!(
        "{} | AUD {}/night | {} total | {} to {} | {}",
        r.quote.property,
        money(nightly(r.total_cents, v.nights)),
        money(r.total_cents),
        v.scope.checkin,
        v.scope.checkout,
        r.quote.url
    );

    let native = env::var_os("PREFIX")
        .map(|p| PathBuf::from(p).join("bin/termux-notification"))
        .filter(|p| p.is_file());

    let telegram = match (
        env::var("STAYWATCH_TELEGRAM_TOKEN"),
        env::var("STAYWATCH_TELEGRAM_CHAT"),
    ) {
        (Ok(token), Ok(chat)) => Some((token, chat)),
        _ => None,
    };

    for channel in ["termux", "telegram"] {
        if channel == "termux" && native.is_none() {
            continue;
        }

        if channel == "telegram" && telegram.is_none() {
            continue;
        }

        let mut db = database()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let previous: Option<u64> = tx.query_row(
            "SELECT MIN(total) FROM alerts
             WHERE scope=?1 AND threshold=?2 AND channel=?3",
            params![key, v.threshold_nightly_cents, channel],
            |row| row.get(0),
        )?;

        if previous.is_some_and(|p| r.total_cents >= p) {
            continue;
        }

        let success = if channel == "termux" {
            Command::new("timeout")
                .arg("15s")
                .arg(native.as_ref().unwrap())
                .args(["--title", "STAYWATCH PRICE ALERT", "--content"])
                .arg(&message)
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        } else {
            let (token, chat) = telegram.as_ref().unwrap();

            http.post(format!(
                "https://api.telegram.org/bot{}/sendMessage",
                token
            ))
            .form(&[
                ("chat_id", chat.as_str()),
                ("text", message.as_str()),
            ])
            .send()
            .ok()
            .filter(|r| r.status().is_success())
            .and_then(|r| r.json::<Value>().ok())
            .and_then(|v| v["ok"].as_bool())
            .unwrap_or(false)
        };

        if success {
            tx.execute(
                "INSERT OR IGNORE INTO alerts
                 (scope,threshold,channel,total,sent)
                 VALUES (?1,?2,?3,?4,?5)",
                params![
                    key,
                    v.threshold_nightly_cents,
                    channel,
                    r.total_cents,
                    timestamp()
                ],
            )?;

            tx.commit()?;
            println!("[ALERT] {} | SENT", channel);
        } else {
            println!("[ALERT] {} | DELIVERY FAILED", channel);
        }
    }

    Ok(())
}

fn cycle(c: &Config, http: &Client) -> Result<()> {
    let (scope, _) = c.scope()?;
    let mut db = database()?;

    // Bounded concurrency: maximum four simultaneous feeds.
    for group in c.feeds.chunks(4) {
        let results = thread::scope(|s| {
            let handles: Vec<_> = group.iter()
                .map(|f| s.spawn(move || fetch(http, f)))
                .collect();

            handles.into_iter()
                .map(|h| {
                    h.join().unwrap_or_else(|_| {
                        Err(anyhow!("feed worker failed"))
                    })
                })
                .collect::<Vec<_>>()
        });

        for (feed, result) in group.iter().zip(results) {
            let source = format!("feed:{}", feed.name);

            match result {
                Ok(items) => {
                    ingest(&mut db, c, &scope, &source, items)?;
                }
                Err(e) => {
                    store_batch(
                        &mut db, &scope, &source,
                        "ERROR", &e.to_string(), &[]
                    )?;
                }
            }
        }
    }

    let status = view(c)?;
    show(&status);
    notify(&status, http)?;

    Ok(())
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn html(v: &View) -> String {
    let mut page = String::from(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="refresh" content="60">
<title>STAYWATCH</title>
<style>
*{box-sizing:border-box}
body{margin:auto;padding:18px;max-width:760px;background:#10151c;color:#e8eef5;font:16px system-ui}
h1{letter-spacing:3px;font-size:25px}
h2{font-size:18px;margin-top:28px}
article{padding:16px;margin:10px 0;border:1px solid #394555;border-radius:12px;background:#19212b}
a{color:#92c9ff;overflow-wrap:anywhere}
small{color:#a5b1bd}
strong{color:#9ee6b1}
.price{font-size:28px;font-weight:bold}
</style></head><body><h1>STAYWATCH 3.0</h1>"#,
    );

    page.push_str(&format!(
        "<article>{}<p>{} to {}</p>\
         <small>{} nights | {} adult(s) | AUD</small>\
         <p>Threshold: {}/night</p>\
         Configured feeds: {}</article>",
        escape(&v.scope.destination),
        escape(&v.scope.checkin),
        escape(&v.scope.checkout),
        v.nights,
        v.scope.adults,
        money(v.threshold_nightly_cents),
        v.feed_count
    ));

    page.push_str("<h2>Fresh eligible prices</h2>");

    if v.quotes.is_empty() {
        page.push_str(
            "<article>UNKNOWN — no eligible fresh quotes.</article>"
        );
    }

    for r in &v.quotes {
        page.push_str(&format!(
            "<article><strong>{}</strong>\
             <p class=\"price\">{}/night</p>\
             <p>{} total</p><small>{} | {}</small>\
             <p><a rel=\"noreferrer\" href=\"{}\">View accommodation</a></p>\
             </article>",
            escape(&r.quote.property),
            money(nightly(r.total_cents, v.nights)),
            money(r.total_cents),
            escape(&r.source),
            escape(&r.quote.observed_at),
            escape(&r.quote.url)
        ));
    }

    page.push_str("<h2>Provider health</h2>");

    for h in &v.health {
        page.push_str(&format!(
            "<article>{}: <strong>{}</strong><p>{}</p></article>",
            escape(h["source"].as_str().unwrap_or("UNKNOWN")),
            escape(h["status"].as_str().unwrap_or("UNKNOWN")),
            escape(h["detail"].as_str().unwrap_or(""))
        ));
    }

    page.push_str("<h2>Accommodation search</h2>");

    for (name, url) in &v.manual_links {
        page.push_str(&format!(
            "<article><a rel=\"noreferrer\" href=\"{}\">{}</a></article>",
            escape(url),
            escape(name)
        ));
    }

    page.push_str(
        "<small>Manual links are not verified live prices. \
         Refreshes every 60 seconds. \
         <a href=\"/api/status\">JSON API</a></small></body></html>"
    );

    page
}

fn serve(server: Server) {
    for request in server.incoming_requests() {
        let host_ok = request.headers().iter().any(|h| {
            h.field.equiv("Host")
                && matches!(
                    h.value.as_str(),
                    "127.0.0.1:8765" | "localhost:8765"
                )
        });

        let path = request.url().to_string();

        let (code, mime, body) =
            if !host_ok || request.method() != &Method::Get {
                (403, "text/plain", "Forbidden".into())
            } else if path != "/" && path != "/api/status" {
                (404, "text/plain", "Not found".into())
            } else {
                match config().and_then(|c| view(&c)) {
                    Ok(v) if path == "/api/status" => (
                        200,
                        "application/json",
                        serde_json::to_string(&v)
                            .unwrap_or_else(|_| "{}".into())
                    ),
                    Ok(v) => (200, "text/html", html(&v)),
                    Err(_) => (
                        503,
                        "text/plain",
                        "Configuration or database error. Check Termux.".into()
                    ),
                }
            };

        let response = Response::from_string(body)
            .with_status_code(StatusCode(code))
            .with_header(
                Header::from_bytes(
                    "Content-Type",
                    format!("{}; charset=utf-8", mime)
                ).unwrap()
            )
            .with_header(
                Header::from_bytes("Cache-Control", "no-store").unwrap()
            )
            .with_header(
                Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap()
            )
            .with_header(
                Header::from_bytes(
                    "Content-Security-Policy",
                    "default-src 'none'; style-src 'unsafe-inline'; \
                     frame-ancestors 'none'; base-uri 'none'"
                ).unwrap()
            );

        let _ = request.respond(response);
    }
}

fn bind() -> Result<Server> {
    Server::http(ADDRESS).map_err(|e| anyhow!("{}", e))
}

fn watch(http: &Client) -> ! {
    loop {
        let delay = match config() {
            Ok(c) => {
                if let Err(e) = cycle(&c, http) {
                    eprintln!("[CYCLE ERROR] {:#}", e);
                }

                c.interval_minutes * 60 + timestamp() as u64 % 31
            }
            Err(e) => {
                eprintln!("[CONFIG ERROR] {:#}", e);
                60
            }
        };

        println!("[SLEEP] {} seconds", delay);
        thread::sleep(Duration::from_secs(delay));
    }
}

fn history() -> Result<()> {
    let db = database()?;
    let mut statement = db.prepare(
        "SELECT source,scope,payload,first_seen
         FROM history ORDER BY first_seen,rowid"
    )?;
    let mut rows = statement.query([])?;

    while let Some(row) = rows.next()? {
        let payload: String = row.get(2)?;
        let scope: String = row.get(1)?;

        println!("{}", json!({
            "source": row.get::<_, String>(0)?,
            "scope": serde_json::from_str::<Value>(&scope)?,
            "record": serde_json::from_str::<Value>(&payload)?,
            "first_seen": row.get::<_, i64>(3)?
        }));
    }

    Ok(())
}

fn import(source: &str, path: &Path) -> Result<()> {
    ensure!(clean(source), "invalid source name");

    let c = config()?;
    let (scope, _) = c.scope()?;
    let items = read_quotes(File::open(path)?)?;
    let mut db = database()?;

    let rejected = ingest(
        &mut db,
        &c,
        &scope,
        &format!("import:{}", source),
        items,
    )?;

    let status = view(&c)?;
    show(&status);
    notify(&status, &client()?)?;

    ensure!(rejected == 0, "{} observations rejected", rejected);
    Ok(())
}

fn help() {
    println!(
        "STAYWATCH 3.0\n\
         run       Monitor + localhost Web UI\n\
         once      Execute one monitoring cycle\n\
         watch     Continuous terminal monitoring\n\
         serve     Localhost Web UI only\n\
         status    Current eligible quotes\n\
         json      Current machine-readable status\n\
         history   Historical JSONL observations\n\
         config    Configuration path\n\
         init      Initialise without overwriting\n\
         import SOURCE FILE --retention-permitted\n\
         help      Display commands"
    );
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    let command = args.get(1).map(String::as_str).unwrap_or("run");

    match command {
        "init" => initialise()?,
        "config" => println!("{}", config_path()?.display()),
        "status" => show(&view(&config()?)?),
        "json" => println!("{}", serde_json::to_string_pretty(&view(&config()?)?)?),
        "history" => history()?,
        "once" => cycle(&config()?, &client()?)?,
        "watch" => watch(&client()?),
        "serve" => {
            println!("http://{}", ADDRESS);
            serve(bind()?);
        }
        "run" => {
            let server = bind()?;
            println!("[WEB] http://{}", ADDRESS);
            thread::spawn(move || serve(server));
            watch(&client()?);
        }
        "import" => {
            ensure!(
                args.len() == 5 && args[4] == "--retention-permitted",
                "usage: import SOURCE FILE --retention-permitted"
            );

            import(&args[2], Path::new(&args[3]))?;
        }
        "help" | "--help" | "-h" => help(),
        _ => bail!("unknown command: {}", command),
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monetary_precision() {
        assert_eq!(cents("31.09").unwrap(), 3109);
        assert_eq!(cents("150.5").unwrap(), 15050);
        assert_eq!(cents("31").unwrap(), 3100);
    }

    #[test]
    fn monetary_rejection() {
        for s in ["0", "-1", "NaN", "1.001", "1e3", "999999999999999999999"] {
            assert!(cents(s).is_err());
        }
    }

    #[test]
    fn nightly_rounding() {
        assert_eq!(nightly(10000, 3), 3333);
        assert_eq!(nightly(10001, 3), 3334);
    }

    #[test]
    fn default_scope() {
        let c = Config::default();
        let (s, nights) = c.scope().unwrap();
        assert_eq!(nights, 3);
        assert_eq!(s.currency, "AUD");
        assert_eq!(s.adults, 1);
    }

    #[test]
    fn secure_url_validation() {
        assert!(secure_url("https://example.com/").is_ok());
        assert!(secure_url("http://example.com/").is_err());
        assert!(secure_url("https://user:pass@example.com/").is_err());
    }

    #[test]
    fn html_escaping() {
        assert_eq!(
            escape("<script>"),
            "&lt;script&gt;"
        );
    }

    fn quote(s: &Scope) -> Value {
        let q = Quote {
            scope: s.clone(),
            property: "Test property".into(),
            total: "300.00".into(),
            available: true,
            includes_all_mandatory_fees: true,
            url: "https://example.com/".into(),
            observed_at: Utc::now().to_rfc3339(),
        };
        serde_json::to_value(q).unwrap()
    }

    #[test]
    fn quote_scope_validation() {
        let c = Config::default();
        let (s, _) = c.scope().unwrap();

        assert!(validate(quote(&s), &s, 60, "test").is_ok());

        let mut q = quote(&s);
        q["currency"] = json!("USD");

        assert!(validate(q, &s, 60, "test").is_err());
    }

    #[test]
    fn stale_quote_rejection() {
        let (s, _) = Config::default().scope().unwrap();
        let mut q = quote(&s);

        q["observed_at"] =
            json!((Utc::now() - CDuration::hours(3)).to_rfc3339());

        assert!(validate(q, &s, 60, "test").is_err());
    }

    #[test]
    fn missing_fee_rejection() {
        let (s, _) = Config::default().scope().unwrap();
        let mut q = quote(&s);

        q["includes_all_mandatory_fees"] = json!(false);

        assert!(validate(q, &s, 60, "test").is_err());
    }

    #[test]
    fn database_deduplication_and_replacement() {
        let mut db = Connection::open_in_memory().unwrap();
        schema(&db).unwrap();

        let c = Config::default();
        let (s, _) = c.scope().unwrap();
        let r = validate(quote(&s), &s, 60, "test").unwrap();

        store_batch(
            &mut db, &s, "test", "OK", "",
            std::slice::from_ref(&r)
        ).unwrap();

        store_batch(
            &mut db, &s, "test", "OK", "", &[r]
        ).unwrap();

        let count: i64 = db.query_row(
            "SELECT COUNT(*) FROM history", [], |r| r.get(0)
        ).unwrap();

        assert_eq!(count, 1);

        store_batch(
            &mut db, &s, "test", "EMPTY", "", &[]
        ).unwrap();

        let payload: String = db.query_row(
            "SELECT payload FROM current_batches",
            [],
            |r| r.get(0)
        ).unwrap();

        assert_eq!(payload, "[]");
    }
}
