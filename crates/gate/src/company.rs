//! Signing in with a company account, by OpenID Connect. The provider only says who someone is. Whether
//! they get in is decided here, by the same list as ever, and nothing the provider says can add to it.
//!
//! The browser carries a code and the gate swaps it for the answer itself, so no answer passes through the
//! browser. All the same, its signature, issuer, audience, age and nonce are checked each time.

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as B64},
};
use jsonwebtoken::{
    Algorithm, AlgorithmFamily, DecodingKey, Validation, decode, decode_header,
    errors::ErrorKind,
    jwk::{AlgorithmParameters, Jwk, JwkSet, KeyOperations, PublicKeyUse},
};
use proteus_core::plain;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    auth::{digest, now, random},
    origin,
};

/// How long someone may take at the provider's page.
pub const MINUTES: u64 = 10;
/// How long what the provider says about itself is kept, and how long a failure to reach it is.
const KEEP: Duration = Duration::from_secs(3600);
const PAUSE: Duration = Duration::from_secs(10);
/// How often an unknown key makes the gate ask for the keys again.
const AGAIN: Duration = Duration::from_secs(60);
/// How far the two clocks may be apart, in seconds.
const APART: u64 = 60;
/// Only ones with a public key. With the others, anyone who knows the client secret could write an answer.
const SIGNED: &[Algorithm] = &[
    Algorithm::RS256,
    Algorithm::RS384,
    Algorithm::RS512,
    Algorithm::PS256,
    Algorithm::PS384,
    Algorithm::PS512,
    Algorithm::ES256,
    Algorithm::ES384,
    Algorithm::EdDSA,
];

pub struct Company {
    issuer: String,
    client: String,
    secret: PathBuf,
    /// The one address the provider may send people back to.
    back: String,
    /// What the ID token has to say as well, for a provider that isn't only for one company.
    must: Vec<(String, String)>,
    /// New each time the gate starts. `used` starts empty then, so answers from before don't count.
    run: String,
    known: Mutex<Known>,
    /// Held while the provider is asked about itself, so `known` never waits for it.
    asking: Mutex<()>,
    /// Ways in that were used, until they would have run out anyway.
    used: Mutex<HashMap<String, u64>>,
}

#[derive(Default)]
struct Known {
    provider: Option<(Instant, Provider)>,
    failed: Option<(Instant, String)>,
}

#[derive(Clone)]
struct Provider {
    about: About,
    keys: JwkSet,
}

/// What a provider says about itself.
#[derive(Clone, Deserialize)]
struct About {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
    #[serde(default)]
    authorization_response_iss_parameter_supported: bool,
}

/// What the browser keeps while its person is at the provider. It's signed, so it's ours when it comes back.
#[derive(Serialize, Deserialize)]
pub struct Trip {
    run: String,
    state: String,
    nonce: String,
    verifier: String,
    ends: u64,
}

/// What the provider puts on the address it sends people back to.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Back {
    code: Option<String>,
    state: Option<String>,
    iss: Option<String>,
    error: Option<String>,
}

impl Trip {
    /// Whether this is the sign-in that an answer belongs to.
    pub fn fits(&self, back: &Back) -> bool {
        back.state.as_ref().is_some_and(|s| digest(s) == digest(&self.state))
    }
}

/// Who the provider says this is. The address is only here if the provider has verified it.
pub struct Who {
    pub issuer: String,
    pub id: String,
    pub email: Option<String>,
    /// What it gives as the address without vouching for it. Only ever for the log.
    pub claimed: Option<String>,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    aud: Value,
    iat: f64,
    nonce: Option<String>,
    azp: Option<String>,
    email: Option<String>,
    email_verified: Option<Value>,
    #[serde(flatten)]
    rest: HashMap<String, Value>,
}

/// An address for the gate itself to call. Plain http is only for a provider on this machine, or one
/// elsewhere could have the secret sent to something that listens here.
fn address(what: &str, url: &str, here: bool) -> Result<()> {
    let (scheme, rest) = url.split_once("://").unwrap_or_default();
    let host = rest.split(['/', '?']).next().unwrap_or("");
    ensure!(here || scheme == "https", "the provider's {what} must use https");
    ensure!(
        url.is_ascii() && !url.contains(['#', '\\', '@']) && !url.chars().any(|c| c.is_whitespace() || c.is_control()),
        "the provider's {what} is an odd address"
    );
    origin::read(&format!("{scheme}://{host}")).with_context(|| format!("the provider's {what}"))?;
    Ok(())
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(10))).max_redirects(0).build().into()
}

/// A short answer in JSON, and nothing but one.
fn json(what: &str, res: Result<axum::http::Response<ureq::Body>, ureq::Error>) -> Result<Value> {
    let mut res = res.map_err(|e| anyhow::anyhow!("asking the provider for {what}: {e}"))?;
    let status = res.status().as_u16();
    let v: Value = res.body_mut().with_config().limit(512 * 1024).read_json().unwrap_or_default();
    // Its own words, for the log. Never the whole answer, which could hold a token.
    let why = [&v["error"], &v["error_description"]].iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(": ");
    ensure!(status == 200, "the provider answered {status} for {what}{}", if why.is_empty() { String::new() } else { format!(", and {}", said(&why)) });
    ensure!(v.is_object(), "the provider's answer for {what} isn't JSON");
    Ok(v)
}

/// One that the provider's keys have, and that could have signed this.
fn key_for<'a>(keys: &'a JwkSet, kid: Option<&str>, alg: Algorithm) -> Option<&'a Jwk> {
    let fits = |k: &&Jwk| {
        let family = match &k.algorithm {
            AlgorithmParameters::RSA(_) => AlgorithmFamily::Rsa,
            AlgorithmParameters::EllipticCurve(_) => AlgorithmFamily::Ec,
            AlgorithmParameters::OctetKeyPair(_) => AlgorithmFamily::Ed,
            _ => return false,
        };
        family == alg.family()
            && k.common.key_algorithm.is_none_or(|a| Algorithm::try_from(a).is_ok_and(|a| a == alg))
            && k.common.public_key_use.as_ref().is_none_or(|u| *u == PublicKeyUse::Signature)
            && k.common.key_operations.as_ref().is_none_or(|o| o.contains(&KeyOperations::Verify))
    };
    let mut all = keys.keys.iter().filter(fits).filter(|k| kid.is_none() || k.common.key_id.as_deref() == kid);
    // Without a name to go by, there has to be only one.
    all.next().filter(|_| all.next().is_none())
}

/// Words from outside, for the log. In quotes, so they can't pass for ours.
fn said(s: &str) -> String {
    format!("{:?}", plain(s, 60))
}

impl Company {
    pub fn new(issuer: &str, client: String, secret: PathBuf, must: Vec<(String, String)>, gate_origin: &str) -> Result<Self> {
        address("issuer", issuer, true).context("--oidc-issuer")?;
        ensure!(!issuer.contains('?'), "--oidc-issuer has no question mark in it");
        ensure!(!client.trim().is_empty(), "--oidc-client is empty");
        for (i, (name, _)) in must.iter().enumerate() {
            let ours = ["iss", "sub", "aud", "azp", "exp", "iat", "nbf", "nonce", "email", "email_verified"].contains(&name.as_str());
            ensure!(!ours && name.trim() == name, "--oidc-claim can't be about {name:?}");
            ensure!(!must[..i].iter().any(|m| m.0 == *name), "--oidc-claim has {name} twice");
        }
        let one = Self {
            issuer: issuer.into(),
            client,
            secret,
            back: format!("{gate_origin}/signin/back"),
            must,
            run: random(),
            known: Mutex::default(),
            asking: Mutex::default(),
            used: Mutex::default(),
        };
        one.secret()?;
        Ok(one)
    }

    fn secret(&self) -> Result<String> {
        let text = fs::read_to_string(&self.secret).with_context(|| format!("reading {}", self.secret.display()))?;
        ensure!(!text.trim().is_empty(), "{} is empty", self.secret.display());
        Ok(text.trim().into())
    }

    /// Where people sign in, as which app, and what they have to be. A change ends every session from before.
    pub fn way(&self) -> String {
        let must = self.must.iter().map(|(k, v)| format!("\n{k}={v}")).collect::<String>();
        format!("{}\n{}{must}", self.name(), self.client)
    }
    /// As sessions and people are tied to it. Providers differ on the slash at the end, and mean the same.
    pub fn name(&self) -> String {
        self.issuer.trim_end_matches('/').into()
    }

    fn ask(&self) -> Result<Provider> {
        let agent = agent();
        let v = json("its settings", agent.get(format!("{}/.well-known/openid-configuration", self.name())).call())?;
        let about: About = serde_json::from_value(v).context("the provider's settings lack something")?;
        ensure!(
            about.issuer.strip_suffix('/').unwrap_or(&about.issuer) == self.name(),
            "the provider calls itself {}, not {}",
            said(&about.issuer),
            self.issuer
        );
        for (what, url) in [("sign-in page", &about.authorization_endpoint), ("token address", &about.token_endpoint), ("list of keys", &about.jwks_uri)] {
            address(what, url, self.issuer.starts_with("http://"))?;
        }
        let keys = json("its keys", agent.get(&about.jwks_uri).call())?;
        // One of a kind that isn't known here says nothing against the others.
        let keys: Vec<Jwk> = keys["keys"].as_array().into_iter().flatten().filter_map(|k| serde_json::from_value(k.clone()).ok()).collect();
        ensure!(!keys.is_empty(), "the provider's keys can't be read");
        Ok(Provider { about, keys: JwkSet { keys } })
    }

    /// What is known already, without asking: a recent answer, or that there was none a moment ago.
    fn known(&self, older: Duration) -> Option<Result<Provider>> {
        let known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, p)) = &known.provider
            && at.elapsed() < older
        {
            return Some(Ok(p.clone()));
        }
        // Everyone who presses the button would wait for a provider that is down.
        known.failed.as_ref().filter(|(at, _)| at.elapsed() < PAUSE).map(|(_, why)| Err(anyhow::anyhow!("{why}")))
    }

    /// From memory if it's recent. `older` asks again if it's from before then.
    fn provider(&self, older: Duration) -> Result<Provider> {
        if let Some(p) = self.known(older) {
            return p;
        }
        let _one = self.asking.lock().unwrap_or_else(|e| e.into_inner());
        // Someone else may have asked while this one waited.
        if let Some(p) = self.known(older) {
            return p;
        }
        let got = self.ask();
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        match &got {
            Ok(p) => *known = Known { provider: Some((Instant::now(), p.clone())), failed: None },
            Err(e) => known.failed = Some((Instant::now(), format!("{e:#}"))),
        }
        got
    }

    /// Where to send someone, and what their browser has to bring back.
    pub fn start(&self) -> Result<(String, Trip)> {
        Ok(self.to(self.provider(KEEP)?.about))
    }
    /// The same if that takes asking nobody anything.
    pub fn start_now(&self) -> Option<Result<(String, Trip)>> {
        self.known(KEEP).map(|p| Ok(self.to(p?.about)))
    }
    fn to(&self, about: About) -> (String, Trip) {
        let trip = Trip { run: self.run.clone(), state: random(), nonce: random(), verifier: random(), ends: now() + MINUTES * 60 };
        let challenge = B64.encode(Sha256::digest(trip.verifier.as_bytes()));
        let ask = [
            ("response_type", "code"),
            ("client_id", &self.client),
            ("redirect_uri", &self.back),
            ("scope", "openid email"),
            ("state", &trip.state),
            ("nonce", &trip.nonce),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ];
        let ask = ask.map(|(k, v)| format!("{k}={}", encode(v))).join("&");
        let to = about.authorization_endpoint;
        (format!("{to}{}{ask}", if to.contains('?') { '&' } else { '?' }), trip)
    }

    /// Who came back. Nothing here looks at the list.
    pub fn finish(&self, trip: &Trip, back: &Back) -> Result<Who> {
        ensure!(trip.ends > now(), "it took longer than {MINUTES} minutes");
        ensure!(trip.run == self.run, "the gate was restarted in the middle of it");
        ensure!(trip.fits(back), "the answer belongs to another sign-in");
        let about = self.provider(KEEP)?.about;
        // A provider that names itself here can't be taken for another.
        match &back.iss {
            Some(iss) => ensure!(*iss == about.issuer, "the answer names another provider, {}", said(iss)),
            None => ensure!(!about.authorization_response_iss_parameter_supported, "the answer doesn't say who it's from, and the provider says it does"),
        }
        if let Some(e) = &back.error {
            bail!("the answer is a refusal, {}", said(e));
        }
        let code = back.code.as_ref().context("the answer has no code")?;
        {
            let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
            used.retain(|_, ends| *ends > now());
            ensure!(used.insert(digest(&trip.state), trip.ends).is_none(), "the answer was used before");
        }
        let token = self.swap(&about, code, &trip.verifier)?;
        self.read(&token, &trip.nonce)
    }

    fn swap(&self, about: &About, code: &str, verifier: &str) -> Result<String> {
        let secret = self.secret()?;
        let mut form = vec![("grant_type", "authorization_code"), ("code", code), ("redirect_uri", &self.back), ("code_verifier", verifier)];
        let mut ask = agent().post(&about.token_endpoint).header("accept", "application/json");
        let ways = about.token_endpoint_auth_methods_supported.as_deref();
        if ways.is_none_or(|w| w.iter().any(|w| w == "client_secret_basic")) {
            ask = ask.header("authorization", format!("Basic {}", STANDARD.encode(format!("{}:{}", encode(&self.client), encode(&secret)))));
        } else if ways.is_some_and(|w| w.iter().any(|w| w == "client_secret_post")) {
            form.extend([("client_id", self.client.as_str()), ("client_secret", &secret)]);
        } else {
            bail!("the provider takes neither client_secret_basic nor client_secret_post");
        }
        let v = json("who this is", ask.send_form(form))?;
        Ok(v["id_token"].as_str().context("the provider's answer has no ID token. It has to support OpenID Connect")?.into())
    }

    fn read(&self, token: &str, nonce: &str) -> Result<Who> {
        // It can quote what it can't read.
        let head = decode_header(token).map_err(|e| anyhow::anyhow!("the ID token can't be read: {}", said(&e.to_string())))?;
        ensure!(SIGNED.contains(&head.alg), "the ID token is signed with {:?}, which doesn't prove who wrote it", head.alg);
        let mut p = self.provider(KEEP)?;
        if key_for(&p.keys, head.kid.as_deref(), head.alg).is_none() {
            // Providers change their keys now and then.
            p = self.provider(AGAIN)?;
        }
        // The same provider signs other things for other uses, and says which is which.
        ensure!(!head.typ.as_deref().is_some_and(|t| t.contains('+')), "the provider sent something other than an ID token");
        let mut rules = Validation::new(head.alg);
        rules.leeway = APART;
        rules.validate_nbf = true;
        rules.set_issuer(&[&p.about.issuer]);
        rules.set_audience(&[&self.client]);
        rules.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        let read = |p: &Provider| -> Result<Result<Claims, jsonwebtoken::errors::Error>> {
            let key = key_for(&p.keys, head.kid.as_deref(), head.alg).context("the ID token is signed with a key that the provider doesn't list")?;
            Ok(decode(token, &DecodingKey::from_jwk(key)?, &rules).map(|t| t.claims))
        };
        let mut got = read(&p)?;
        // A new key can go by the old one's name, or by none.
        if got.as_ref().is_err_and(|e| matches!(e.kind(), ErrorKind::InvalidSignature)) {
            p = self.provider(AGAIN)?;
            got = read(&p)?;
        }
        let c = got.context("the ID token isn't good")?;
        ensure!(c.iss == p.about.issuer, "the ID token is from someone else");
        // Another app's token can name this one among others.
        let only = c.aud.as_str().or_else(|| c.aud.as_array().filter(|a| a.len() == 1)?[0].as_str());
        ensure!(only == Some(&self.client) && c.azp.is_none_or(|a| a == self.client), "the ID token is meant for another app");
        ensure!(c.nonce.as_deref() == Some(nonce), "the ID token belongs to another sign-in");
        let now = now() as f64;
        ensure!(c.iat > now - (MINUTES * 60) as f64 && c.iat < now + APART as f64, "the ID token is old, or from the future");
        ensure!(!c.sub.is_empty() && c.sub.len() <= 255 && c.sub.chars().all(|c| c.is_ascii_graphic()), "the ID token's account has an odd name");
        for (name, value) in &self.must {
            ensure!(c.rest.get(name).and_then(Value::as_str) == Some(value), "the ID token doesn't say {name}={value}, so this account isn't the company's");
        }
        // Some providers write the word in place of the value.
        let sure = c.email_verified.is_some_and(|v| v == true || v == "true");
        Ok(Who { issuer: self.name(), id: c.sub, email: c.email.clone().filter(|_| sure), claimed: c.email })
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use jsonwebtoken::{EncodingKey, Header, encode as encode_token};
    use serde_json::json;

    use super::*;

    fn keys(v: Value) -> JwkSet {
        serde_json::from_value(json!({ "keys": v })).unwrap()
    }

    #[test]
    fn only_a_key_that_is_named_and_fits_is_used() {
        let rsa = |kid: &str| json!({ "kty": "RSA", "kid": kid, "n": "AQAB", "e": "AQAB" });
        let has = |v: Value, kid, alg| key_for(&keys(v), kid, alg).is_some();
        assert!(has(json!([rsa("a"), rsa("b")]), Some("a"), Algorithm::RS256));
        assert!(has(json!([rsa("a")]), None, Algorithm::PS256), "the only one needs no name");
        assert!(!has(json!([rsa("a"), rsa("b")]), None, Algorithm::RS256), "and two do");
        assert!(!has(json!([rsa("a")]), Some("b"), Algorithm::RS256));
        assert!(!has(json!([rsa("a")]), Some("a"), Algorithm::ES256), "another kind of key");
        assert!(!has(json!([{ "kty": "RSA", "kid": "a", "n": "AQAB", "e": "AQAB", "use": "enc" }]), Some("a"), Algorithm::RS256));
        assert!(!has(json!([{ "kty": "RSA", "kid": "a", "n": "AQAB", "e": "AQAB", "key_ops": ["encrypt"] }]), Some("a"), Algorithm::RS256));
        assert!(!has(json!([{ "kty": "RSA", "kid": "a", "n": "AQAB", "e": "AQAB", "alg": "RS512" }]), Some("a"), Algorithm::RS256));
        assert!(!has(json!([{ "kty": "oct", "kid": "a", "k": "AQAB" }]), Some("a"), Algorithm::HS256), "a key both sides know proves nothing");
    }

    /// A provider that answers with its settings and whatever keys it has, and counts how often.
    fn provider() -> (String, Arc<AtomicUsize>, Arc<Mutex<Value>>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", server.local_addr().unwrap());
        let about = json!({ "issuer": at, "authorization_endpoint": format!("{at}/a"), "token_endpoint": format!("{at}/t"), "jwks_uri": format!("{at}/k") });
        let (asked, keys) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(json!([key("a", 0)]))));
        let (n, k) = (asked.clone(), keys.clone());
        std::thread::spawn(move || {
            for s in server.incoming() {
                let (mut s, mut b) = (s.unwrap(), [0; 4096]);
                let got = s.read(&mut b).unwrap();
                n.fetch_add(1, Ordering::Relaxed);
                let body = if b[..got].starts_with(b"GET /k ") { json!({ "keys": *k.lock().unwrap() }) } else { about.clone() }.to_string();
                write!(s, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (at, asked, keys)
    }
    /// The public halves of the keys made of 32 ones and 32 twos.
    fn key(kid: &str, which: usize) -> Value {
        let x = ["iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w", "gTl3Dqh9F19Wo1Rmw0x-zMuNipG07jeiXfYPW4_Js5Q"][which];
        json!({ "kty": "OKP", "crv": "Ed25519", "kid": kid, "x": x })
    }
    fn token(at: &str, kid: &str, which: u8) -> String {
        let der = [b"\x30\x2e\x02\x01\x00\x30\x05\x06\x03\x2b\x65\x70\x04\x22\x04\x20".as_slice(), &[which + 1; 32]].concat();
        let head = Header { kid: Some(kid.into()), ..Header::new(Algorithm::EdDSA) };
        let claims = json!({ "iss": at, "aud": "proteus", "sub": "ana", "iat": now(), "exp": now() + 60, "nonce": "n" });
        encode_token(&head, &claims, &EncodingKey::from_ed_der(&der)).unwrap()
    }

    #[test]
    fn a_new_key_under_the_old_name_is_asked_for_once_a_minute_at_most() {
        let (at, asked, keys) = provider();
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("s"), "x").unwrap();
        let c = Company::new(&at, "proteus".into(), d.path().join("s"), vec![], "https://gate.example.net").unwrap();
        assert_eq!(c.read(&token(&at, "a", 0), "n").unwrap().id, "ana");
        *keys.lock().unwrap() = json!([key("a", 1)]);
        // Too soon: whoever sends bad answers can't make the gate ask each time.
        assert!(c.read(&token(&at, "a", 1), "n").is_err());
        assert_eq!(asked.load(Ordering::Relaxed), 2);
        c.known.lock().unwrap().provider.as_mut().unwrap().0 -= AGAIN + Duration::from_secs(1);
        assert_eq!(c.read(&token(&at, "a", 1), "n").unwrap().id, "ana");
        assert!(c.read(&token(&at, "a", 0), "n").is_err(), "and the old one is no good any more");
        assert_eq!(asked.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn plain_http_is_only_for_a_provider_on_this_machine() {
        for (url, here, fine) in [
            ("http://127.0.0.1:1/t", true, true),
            ("http://localhost/t", true, true),
            ("http://127.0.0.1:1/t", false, false),
            ("http://localhost/t", false, false),
            ("https://login.example.com/t?x=1", false, true),
            ("http://login.example.com/t", true, false),
            ("https://login.ex\u{e4}mple.com/t", false, false),
            ("https://a@login.example.com/t", false, false),
        ] {
            assert_eq!(address("address", url, here).is_ok(), fine, "{url} {here}");
        }
    }

    #[test]
    fn settings_are_kept_keys_are_asked_for_again_and_a_provider_that_is_down_is_left_alone() {
        let (at, asked, _) = provider();
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("s"), "x").unwrap();
        let c = Company::new(&at, "proteus".into(), d.path().join("s"), vec![], "https://gate.example.net").unwrap();
        let count = || asked.load(Ordering::Relaxed);
        c.start().unwrap();
        c.start().unwrap();
        c.provider(AGAIN).unwrap();
        assert_eq!(count(), 2, "once for the settings and once for the keys");
        let back = |by: Duration| c.known.lock().unwrap().provider.as_mut().unwrap().0 -= by;
        back(AGAIN + Duration::from_secs(1));
        c.start().unwrap();
        assert_eq!(count(), 2);
        c.provider(AGAIN).unwrap();
        assert_eq!(count(), 4, "for a key it hadn't seen");
        // Now it's gone, as far as this gate can tell.
        let gone = Company {
            issuer: "http://127.0.0.1:1".into(),
            ..Company::new(&at, "proteus".into(), d.path().join("s"), vec![], "https://gate.example.net").unwrap()
        };
        assert!(gone.start().is_err());
        let first = gone.known.lock().unwrap().failed.as_ref().unwrap().0;
        assert!(gone.start().is_err());
        assert_eq!(gone.known.lock().unwrap().failed.as_ref().unwrap().0, first, "it wasn't asked again right away");
    }
}
