//! Structs of page props: `#[derive(Inertia)]` renders a struct as its page, and fields such as
//! [`Deferred<T>`] hold the props that helpers such as [`defer`](super::defer) build.
//!
//! The struct serializes as Serde writes it, so its field names follow `rename` and `rename_all`.
//! A wrapper field can't serialize its prop, which may be a callback, so while the struct
//! serializes, each wrapper hands its prop over and writes a placeholder in its place. The
//! placeholders are then swapped for the props.

use std::cell::RefCell;
use std::fmt;
use std::marker::PhantomData;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use serde_json::Value;

use super::{Page, Prop, Props, render};
use crate::error::{Error, Result};

thread_local! {
    /// The props that wrapper fields handed over while a struct of props serializes, or `None`
    /// outside [`props_of`].
    static TAKEN: RefCell<Option<Vec<Prop>>> = const { RefCell::new(None) };
}

/// Marks a placeholder for the prop at an index of [`TAKEN`].
const PLACEHOLDER: &str = "\u{0}laravel::inertia::prop:";

/// The props of a struct of page props, with each wrapper field's prop in its place.
fn props_of<T: Serialize>(props: T) -> Result<Props> {
    let previous = TAKEN.with(|taken| taken.borrow_mut().replace(Vec::new()));
    let value = serde_json::to_value(props);
    let taken = TAKEN
        .with(|taken| std::mem::replace(&mut *taken.borrow_mut(), previous))
        .unwrap_or_default();
    let fail = |message: String| crate::error::fail(format!("the page props can't be serialized: {message}"));

    let mut taken: Vec<Option<Prop>> = taken.into_iter().map(Some).collect();
    let props = match value.map_err(|error| fail(error.to_string()))? {
        Value::Object(object) => object
            .into_iter()
            .map(|(key, value)| {
                let prop = placeholder(&value)
                    .and_then(|index| taken.get_mut(index)?.take())
                    .unwrap_or_else(|| Prop::value(value));
                (key, prop)
            })
            .collect(),
        Value::Null => Props::new(),
        other => return Err(fail(format!("they must be an object, not `{other}`"))),
    };
    // A wrapper nested in another value would send its placeholder as text...
    if taken.iter().any(Option::is_some) {
        return Err(fail(
            "a prop such as `Deferred<T>` must be a field of the page props themselves, not of a value inside them"
                .to_owned(),
        ));
    }
    Ok(props)
}

fn placeholder(value: &Value) -> Option<usize> {
    value.as_str()?.strip_prefix(PLACEHOLDER)?.parse().ok()
}

/// Render a struct of page props as the page `component`, which `#[derive(Inertia)]` does when a
/// handler returns the struct.
#[doc(hidden)]
#[track_caller]
pub fn __render<T: Serialize>(component: &str, props: T) -> Page {
    match props_of(props) {
        Ok(props) => render(component, props),
        Err(error) => Page::new(Err(error)),
    }
}

/// The props of a struct that `#[derive(Inertia)]` with `#[inertia(shared)]` converts for
/// [`Middleware::share`](super::Middleware::share). A struct that can't be serialized fails every
/// page it's shared with.
#[doc(hidden)]
pub fn __shared<T: Serialize>(props: T) -> Props {
    props_of(props).unwrap_or_else(|error| {
        let failure = super::try_lazy(move || async move { Err::<(), Error>(error) });
        Props::new().with("__shared", failure.always())
    })
}

/// The page component of a struct of props, which `#[derive(Inertia)]` implements, for
/// [`TestResponse::assert_page`](crate::testing).
#[doc(hidden)]
pub trait __Component {
    const __COMPONENT: &'static str;
}

macro_rules! wrappers {
    ($($(#[$doc:meta])* $name:ident: $helper:literal, $optional:literal;)*) => {$(
        $(#[$doc])*
        ///
        /// Build the prop with
        #[doc = concat!("[`inertia::", $helper, "`](super::", $helper, ")")]
        /// as you would in `props!`, and convert it with `.into()`. The prop's type isn't checked
        /// against `T`, which only describes the prop for `wayfinder:generate`.
        pub struct $name<T> {
            prop: Mutex<Option<Prop>>,
            value: PhantomData<fn() -> T>,
        }

        impl<T> From<Prop> for $name<T> {
            fn from(prop: Prop) -> Self {
                Self {
                    prop: Mutex::new(Some(prop)),
                    value: PhantomData,
                }
            }
        }

        impl<T> fmt::Debug for $name<T> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }

        impl<T> Serialize for $name<T> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
                let prop = self.prop.lock().unwrap_or_else(PoisonError::into_inner).take();
                let index = TAKEN.with(|taken| {
                    let mut taken = taken.borrow_mut();
                    let taken = taken.as_mut()?;
                    taken.push(prop?);
                    Some(taken.len() - 1)
                });
                match index {
                    Some(index) => serializer.serialize_str(&format!("{PLACEHOLDER}{index}")),
                    None => Err(serde::ser::Error::custom(concat!(
                        "a `", stringify!($name), "` prop is only sent as a field of page props that ",
                        "derive `Inertia`, or that derive it with `#[inertia(shared)]`, and only once"
                    ))),
                }
            }
        }

        #[cfg(feature = "wayfinder")]
        impl<T: crate::wayfinder::TypeScript> crate::wayfinder::TypeScript for $name<T> {
            fn typescript(types: &mut crate::wayfinder::Types) -> String {
                T::typescript(types)
            }

            fn __optional() -> bool {
                $optional
            }
        }
    )*};
}

wrappers! {
    /// A [deferred](super::defer) prop: the client fetches it right after the page loads, so
    /// it's optional in the page's TypeScript type.
    Deferred: "defer", true;
    /// An [optional](super::optional) prop, sent only when a partial reload asks for it, so it's
    /// optional in the page's TypeScript type.
    Optional: "optional", true;
    /// A [lazy](super::lazy) prop, computed only when the response includes it.
    Lazy: "lazy", false;
    /// A [once](super::once) prop, which the client remembers on later visits.
    Once: "once", false;
    /// An [always](super::always) prop, sent with every response, even partial reloads.
    Always: "always", false;
    /// A [merge](super::merge) prop, appended to the client's value rather than replacing it.
    Merge: "merge", false;
}
