//! TSK-132 -- flux d'octets asynchrone sur `WebSocket`, pendant wasm32 du
//! `TcpStream` bloquant natif (`auth/handler.rs`, `world/socket.rs`,
//! strictement inchangés -- ce fichier n'est jamais compilé/lié dans le
//! binaire Quest3D/Bevy, `#[cfg(target_arch = "wasm32")]` uniquement, voir
//! `lib.rs`).
//!
//! Le navigateur n'autorise ni TCP brut ni lecture bloquante (un seul
//! thread, partagé avec la boucle d'événements JS) -- `WsByteStream`
//! fournit juste de quoi rejouer les mêmes séquences read/write que le
//! code natif, en async : `read_exact(n).await` bufferise les trames
//! binaires reçues via `onmessage` et réveille la tâche en attente
//! (`Waker`), `write_all` reste synchrone (`WebSocket::send` ne bloque
//! jamais côté navigateur).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{BinaryType, MessageEvent, WebSocket};

struct Inner {
    buffer: VecDeque<u8>,
    waker: Option<Waker>,
    closed: bool,
    error: Option<String>,
}

pub struct WsByteStream {
    pub(crate) ws: WebSocket,
    inner: Rc<RefCell<Inner>>,
    // Gardées en vie tant que le flux existe -- sinon droppées et les
    // callbacks JS correspondants ne se déclenchent plus jamais.
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(JsValue)>,
    _on_close: Closure<dyn FnMut(JsValue)>,
}

struct WaitOpen {
    state: Rc<RefCell<Option<Result<(), String>>>>,
    waker: Rc<RefCell<Option<Waker>>>,
}

impl Future for WaitOpen {
    type Output = Result<(), String>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if let Some(result) = self.state.borrow_mut().take() {
            return Poll::Ready(result);
        }
        *self.waker.borrow_mut() = Some(cx.waker().clone());
        Poll::Pending
    }
}

struct ReadExact<'a> {
    inner: &'a Rc<RefCell<Inner>>,
    n: usize,
}

impl<'a> Future for ReadExact<'a> {
    type Output = Result<Vec<u8>, String>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut inner = self.inner.borrow_mut();
        if inner.buffer.len() >= self.n {
            let out: Vec<u8> = inner.buffer.drain(..self.n).collect();
            return Poll::Ready(Ok(out));
        }
        if let Some(e) = inner.error.take() {
            return Poll::Ready(Err(e));
        }
        if inner.closed {
            return Poll::Ready(Err("WebSocket fermé avant réception complète".to_string()));
        }
        inner.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl WsByteStream {
    pub async fn connect(url: &str) -> Result<Self, String> {
        let ws = WebSocket::new(url).map_err(|e| format!("{e:?}"))?;
        ws.set_binary_type(BinaryType::Arraybuffer);

        let inner = Rc::new(RefCell::new(Inner {
            buffer: VecDeque::new(),
            waker: None,
            closed: false,
            error: None,
        }));

        let open_state: Rc<RefCell<Option<Result<(), String>>>> = Rc::new(RefCell::new(None));
        let open_waker: Rc<RefCell<Option<Waker>>> = Rc::new(RefCell::new(None));

        let on_open = {
            let open_state = open_state.clone();
            let open_waker = open_waker.clone();
            Closure::<dyn FnMut()>::new(move || {
                *open_state.borrow_mut() = Some(Ok(()));
                if let Some(w) = open_waker.borrow_mut().take() {
                    w.wake();
                }
            })
        };
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));

        let on_message = {
            let inner = inner.clone();
            Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
                if let Ok(buf) = event.data().dyn_into::<js_sys::ArrayBuffer>() {
                    let array = js_sys::Uint8Array::new(&buf);
                    let mut bytes = vec![0u8; array.length() as usize];
                    array.copy_to(&mut bytes);
                    let mut inner = inner.borrow_mut();
                    inner.buffer.extend(bytes);
                    if let Some(w) = inner.waker.take() {
                        w.wake();
                    }
                }
            })
        };
        ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));

        let on_error = {
            let inner = inner.clone();
            let open_state = open_state.clone();
            let open_waker = open_waker.clone();
            Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
                let msg = "erreur WebSocket".to_string();
                let mut inner_ref = inner.borrow_mut();
                inner_ref.error = Some(msg.clone());
                if let Some(w) = inner_ref.waker.take() {
                    w.wake();
                }
                drop(inner_ref);
                let mut state = open_state.borrow_mut();
                if state.is_none() {
                    *state = Some(Err(msg));
                }
                if let Some(w) = open_waker.borrow_mut().take() {
                    w.wake();
                }
            })
        };
        ws.set_onerror(Some(on_error.as_ref().unchecked_ref()));

        let on_close = {
            let inner = inner.clone();
            Closure::<dyn FnMut(JsValue)>::new(move |_event: JsValue| {
                let mut inner = inner.borrow_mut();
                inner.closed = true;
                if let Some(w) = inner.waker.take() {
                    w.wake();
                }
            })
        };
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));

        WaitOpen { state: open_state, waker: open_waker }.await?;

        Ok(Self { ws, inner, _on_message: on_message, _on_error: on_error, _on_close: on_close })
    }

    pub fn write_all(&self, data: &[u8]) -> Result<(), String> {
        self.ws.send_with_u8_array(data).map_err(|e| format!("{e:?}"))
    }

    pub async fn read_exact(&mut self, n: usize) -> Result<Vec<u8>, String> {
        ReadExact { inner: &self.inner, n }.await
    }
}

/// Cède la main à la boucle d'événements JS -- utilisée uniquement pour
/// l'attente ponctuelle du choix de personnage au login (pas un chemin
/// chaud, un `Waker` dédié serait disproportionné ici, cf. TSK-132).
///
/// TSK-138 -- un `Promise` déjà résolu (`Promise::resolve`) ne cède la main
/// qu'à la *microtask queue* : dans `loop { ...; yield_now().await }`, ça
/// tourne en boucle serrée sans jamais laisser passer une macrotask
/// (`requestAnimationFrame`, timers, rendu, input) -- l'onglet se fige et
/// `pollEvents()` (rAF côté JS, `questClient.js`) ne tourne plus jamais,
/// donc l'event `Characters` déjà en file n'atteint jamais l'UI. `setTimeout`
/// est une macrotask : ça laisse le navigateur respirer entre deux tours.
/// TSK-1202 : `setTimeout` global (navigateur, worker ou Node), plus `window.setTimeout` seul.
pub async fn yield_now() {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        set_timeout(&resolve, 0);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = setTimeout)]
    fn set_timeout(rappel: &js_sys::Function, delai_ms: i32) -> JsValue;
}
