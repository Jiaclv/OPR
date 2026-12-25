//! Port of `odoo/addons/bus/websocket_protocol.py` (unit
//! bus-tls-bus_dispatcher).
//!
//! The websocket protocol constants: the `IntEnum`s (`LifecycleEvent`,
//! `Opcode`, `CloseCode`, `ConnectionState`) become Rust enums with the
//! same discriminants, and the exception classes become constructor
//! functions on `OdooError` (docs/ARCHITECTURE.md — one error type in the
//! port).
//!
//! The Python exception *classes* carry no data the dispatchers could test
//! with `isinstance`; here each constructor prefixes the message with the
//! class name (`[bus.<ExceptionName>] ...`) and the `is_*` predicates
//! recognize that tag — the port of
//! `isinstance(exc, InvalidStateException)` (see the status file).

use odoo::prelude::*;

// ---------------------------------------------------------------------------
// Exceptions
// ---------------------------------------------------------------------------

/// One tagged websocket error: the message is prefixed with the exception
/// class name so the `is_*` predicates can recognize it.
fn tagged(kind: &str, message: impl std::fmt::Display) -> OdooError {
    OdooError::internal(format!("[bus.{kind}] {message}"))
}

/// Whether the message of an error carries one of the websocket tags.
fn has_tag(error: &OdooError, kind: &str) -> bool {
    error.to_string().starts_with(&format!("[bus.{kind}]"))
}

/// The exception kinds of the `WebsocketException` family (the Python
/// subclasses defined in this module; `RateLimitExceededException` is not
/// one of them).
const WEBSOCKET_EXCEPTION_KINDS: [&str; 8] = [
    "WebsocketException",
    "ConnectionClosed",
    "InvalidCloseCodeException",
    "InvalidDatabaseException",
    "InvalidStateException",
    "InvalidWebsocketRequest",
    "PayloadTooLargeException",
    "ProtocolError",
];

/// `WebsocketException`: base class for all websockets exceptions
/// (websocket_protocol.py:4).
pub fn websocket_exception(message: impl Into<String>) -> OdooError {
    tagged("WebsocketException", message.into())
}

/// `isinstance(exc, WebsocketException)` — the family tags only (the
/// `RateLimitExceededException` is not a subclass).
pub fn is_websocket_exception(error: &OdooError) -> bool {
    matches!(error, OdooError::Internal(_))
        && WEBSOCKET_EXCEPTION_KINDS.iter().any(|kind| has_tag(error, kind))
}

/// `ConnectionClosed` (websocket_protocol.py:8): raised when the other end
/// closes the socket without performing the closing handshake.
pub fn connection_closed() -> OdooError {
    tagged(
        "ConnectionClosed",
        "the other end closed the socket without performing the closing handshake",
    )
}

/// `isinstance(exc, ConnectionClosed)`.
pub fn is_connection_closed(error: &OdooError) -> bool {
    has_tag(error, "ConnectionClosed")
}

/// `InvalidCloseCodeException(code)` (websocket_protocol.py:15).
pub fn invalid_close_code(code: u16) -> OdooError {
    tagged("InvalidCloseCodeException", format!("Invalid close code: {code}"))
}

/// `isinstance(exc, InvalidCloseCodeException)`.
pub fn is_invalid_close_code(error: &OdooError) -> bool {
    has_tag(error, "InvalidCloseCodeException")
}

/// `InvalidDatabaseException` (websocket_protocol.py:20): the database
/// probably does not exist anymore, the database is corrupted or the
/// database version doesn't match the server version.
pub fn invalid_database() -> OdooError {
    tagged(
        "InvalidDatabaseException",
        "the database probably does not exist anymore, \
         the database is corrupted or the database version doesn't match the server version",
    )
}

/// `isinstance(exc, InvalidDatabaseException)`.
pub fn is_invalid_database(error: &OdooError) -> bool {
    has_tag(error, "InvalidDatabaseException")
}

/// `InvalidStateException(message)` (websocket_protocol.py:28): raised when
/// an operation is forbidden in the current state. The message is given by
/// the raiser (e.g. `websocket.send` raises it with "Trying to send a frame
/// on a closed socket").
pub fn invalid_state(message: impl Into<String>) -> OdooError {
    tagged("InvalidStateException", message.into())
}

/// `isinstance(exc, InvalidStateException)`.
pub fn is_invalid_state(error: &OdooError) -> bool {
    has_tag(error, "InvalidStateException")
}

/// `InvalidWebsocketRequest` (websocket_protocol.py:32): raised when a
/// websocket request is invalid (format, wrong args).
pub fn invalid_websocket_request() -> OdooError {
    tagged("InvalidWebsocketRequest", "invalid websocket request (format, wrong args)")
}

/// `isinstance(exc, InvalidWebsocketRequest)`.
pub fn is_invalid_websocket_request(error: &OdooError) -> bool {
    has_tag(error, "InvalidWebsocketRequest")
}

/// `PayloadTooLargeException` (websocket_protocol.py:36): raised when a
/// websocket message is too large.
pub fn payload_too_large() -> OdooError {
    tagged("PayloadTooLargeException", "the websocket message is too large")
}

/// `isinstance(exc, PayloadTooLargeException)`.
pub fn is_payload_too_large(error: &OdooError) -> bool {
    has_tag(error, "PayloadTooLargeException")
}

/// `ProtocolError` (websocket_protocol.py:40): raised when a frame format
/// doesn't match expectations.
pub fn protocol_error() -> OdooError {
    tagged("ProtocolError", "the frame format doesn't match expectations")
}

/// `isinstance(exc, ProtocolError)`.
pub fn is_protocol_error(error: &OdooError) -> bool {
    has_tag(error, "ProtocolError")
}

/// `RateLimitExceededException` (websocket_protocol.py:44): raised when a
/// client exceeds the number of request in a given time. Not a
/// `WebsocketException` subclass in Python; not tagged as one either.
pub fn rate_limit_exceeded() -> OdooError {
    tagged("RateLimitExceededException", "rate limit exceeded")
}

/// `isinstance(exc, RateLimitExceededException)`.
pub fn is_rate_limit_exceeded(error: &OdooError) -> bool {
    has_tag(error, "RateLimitExceededException")
}

// ---------------------------------------------------------------------------
// IntEnums
// ---------------------------------------------------------------------------

/// `LifecycleEvent` (websocket_protocol.py:48).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LifecycleEvent {
    OPEN = 0,
    CLOSE = 1,
}

impl LifecycleEvent {
    /// `LifecycleEvent(value)`.
    pub fn from_u8(value: u8) -> Option<LifecycleEvent> {
        match value {
            0 => Some(LifecycleEvent::OPEN),
            1 => Some(LifecycleEvent::CLOSE),
            _ => None,
        }
    }

    /// `LifecycleEvent.value`.
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

/// `Opcode` (websocket_protocol.py:53).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Opcode {
    CONTINUE = 0x00,
    TEXT = 0x01,
    BINARY = 0x02,
    CLOSE = 0x08,
    PING = 0x09,
    PONG = 0x0A,
}

impl Opcode {
    /// `Opcode(value)`.
    pub fn from_u8(value: u8) -> Option<Opcode> {
        match value {
            0x00 => Some(Opcode::CONTINUE),
            0x01 => Some(Opcode::TEXT),
            0x02 => Some(Opcode::BINARY),
            0x08 => Some(Opcode::CLOSE),
            0x09 => Some(Opcode::PING),
            0x0A => Some(Opcode::PONG),
            _ => None,
        }
    }

    /// `Opcode.value`.
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

/// `CloseCode` (websocket_protocol.py:62). The variants keep the
/// SCREAMING_CASE names of the Python `IntEnum` members.
#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CloseCode {
    CLEAN = 1000,
    GOING_AWAY = 1001,
    PROTOCOL_ERROR = 1002,
    INCORRECT_DATA = 1003,
    ABNORMAL_CLOSURE = 1006,
    INCONSISTENT_DATA = 1007,
    MESSAGE_VIOLATING_POLICY = 1008,
    MESSAGE_TOO_BIG = 1009,
    EXTENSION_NEGOTIATION_FAILED = 1010,
    SERVER_ERROR = 1011,
    RESTART = 1012,
    TRY_LATER = 1013,
    BAD_GATEWAY = 1014,
    SESSION_EXPIRED = 4001,
    KEEP_ALIVE_TIMEOUT = 4002,
    KILL_NOW = 4003,
}

impl CloseCode {
    /// `CloseCode(value)`.
    pub fn from_u16(value: u16) -> Option<CloseCode> {
        match value {
            1000 => Some(CloseCode::CLEAN),
            1001 => Some(CloseCode::GOING_AWAY),
            1002 => Some(CloseCode::PROTOCOL_ERROR),
            1003 => Some(CloseCode::INCORRECT_DATA),
            1006 => Some(CloseCode::ABNORMAL_CLOSURE),
            1007 => Some(CloseCode::INCONSISTENT_DATA),
            1008 => Some(CloseCode::MESSAGE_VIOLATING_POLICY),
            1009 => Some(CloseCode::MESSAGE_TOO_BIG),
            1010 => Some(CloseCode::EXTENSION_NEGOTIATION_FAILED),
            1011 => Some(CloseCode::SERVER_ERROR),
            1012 => Some(CloseCode::RESTART),
            1013 => Some(CloseCode::TRY_LATER),
            1014 => Some(CloseCode::BAD_GATEWAY),
            4001 => Some(CloseCode::SESSION_EXPIRED),
            4002 => Some(CloseCode::KEEP_ALIVE_TIMEOUT),
            4003 => Some(CloseCode::KILL_NOW),
            _ => None,
        }
    }

    /// `CloseCode.value`.
    pub fn as_u16(self) -> u16 {
        self as u16
    }
}

/// `ConnectionState` (websocket_protocol.py:81).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConnectionState {
    OPEN = 0,
    CLOSING = 1,
    CLOSED = 2,
}

impl ConnectionState {
    /// `ConnectionState(value)`.
    pub fn from_u8(value: u8) -> Option<ConnectionState> {
        match value {
            0 => Some(ConnectionState::OPEN),
            1 => Some(ConnectionState::CLOSING),
            2 => Some(ConnectionState::CLOSED),
            _ => None,
        }
    }

    /// `ConnectionState.value`.
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exception constructors produce tagged internal errors and the
    /// predicates recognize them (`isinstance` port).
    #[test]
    fn test_exception_predicates() {
        assert!(is_websocket_exception(&connection_closed()));
        assert!(is_websocket_exception(&invalid_state("Trying to send a frame on a closed socket")));
        assert!(is_connection_closed(&connection_closed()));
        assert!(!is_invalid_state(&connection_closed()));

        let state = invalid_state("Trying to send a frame on a closed socket");
        assert!(is_invalid_state(&state));
        assert!(state.to_string().contains("Trying to send a frame on a closed socket"));

        let close_code = invalid_close_code(9999);
        assert!(is_invalid_close_code(&close_code));
        assert!(close_code.to_string().ends_with("Invalid close code: 9999"));

        assert!(is_invalid_database(&invalid_database()));
        assert!(is_invalid_websocket_request(&invalid_websocket_request()));
        assert!(is_payload_too_large(&payload_too_large()));
        assert!(is_protocol_error(&protocol_error()));
        assert!(is_rate_limit_exceeded(&rate_limit_exceeded()));

        // RateLimitExceededException is not a WebsocketException subclass
        assert!(!is_websocket_exception(&rate_limit_exceeded()));
        // unrelated errors match none of the predicates
        let other = OdooError::internal("boom");
        assert!(!is_websocket_exception(&other));
        assert!(!is_invalid_state(&other));
        assert!(!is_rate_limit_exceeded(&other));
    }

    /// The `IntEnum` discriminants and the `value` round trips.
    #[test]
    fn test_enum_values() {
        // LifecycleEvent
        assert_eq!(LifecycleEvent::OPEN as u8, 0);
        assert_eq!(LifecycleEvent::CLOSE as u8, 1);
        assert_eq!(LifecycleEvent::from_u8(1), Some(LifecycleEvent::CLOSE));
        assert_eq!(LifecycleEvent::from_u8(2), None);

        // Opcode
        assert_eq!(Opcode::CONTINUE as u8, 0x00);
        assert_eq!(Opcode::TEXT as u8, 0x01);
        assert_eq!(Opcode::BINARY as u8, 0x02);
        assert_eq!(Opcode::CLOSE as u8, 0x08);
        assert_eq!(Opcode::PING as u8, 0x09);
        assert_eq!(Opcode::PONG as u8, 0x0A);
        assert_eq!(Opcode::from_u8(0x0A), Some(Opcode::PONG));
        assert_eq!(Opcode::from_u8(0x03), None);
        assert_eq!(Opcode::TEXT.as_u8(), Opcode::from_u8(1).unwrap().as_u8());

        // CloseCode
        assert_eq!(CloseCode::CLEAN as u16, 1000);
        assert_eq!(CloseCode::GOING_AWAY as u16, 1001);
        assert_eq!(CloseCode::PROTOCOL_ERROR as u16, 1002);
        assert_eq!(CloseCode::INCORRECT_DATA as u16, 1003);
        assert_eq!(CloseCode::ABNORMAL_CLOSURE as u16, 1006);
        assert_eq!(CloseCode::INCONSISTENT_DATA as u16, 1007);
        assert_eq!(CloseCode::MESSAGE_VIOLATING_POLICY as u16, 1008);
        assert_eq!(CloseCode::MESSAGE_TOO_BIG as u16, 1009);
        assert_eq!(CloseCode::EXTENSION_NEGOTIATION_FAILED as u16, 1010);
        assert_eq!(CloseCode::SERVER_ERROR as u16, 1011);
        assert_eq!(CloseCode::RESTART as u16, 1012);
        assert_eq!(CloseCode::TRY_LATER as u16, 1013);
        assert_eq!(CloseCode::BAD_GATEWAY as u16, 1014);
        assert_eq!(CloseCode::SESSION_EXPIRED as u16, 4001);
        assert_eq!(CloseCode::KEEP_ALIVE_TIMEOUT as u16, 4002);
        assert_eq!(CloseCode::KILL_NOW as u16, 4003);
        assert_eq!(CloseCode::from_u16(4001), Some(CloseCode::SESSION_EXPIRED));
        assert_eq!(CloseCode::from_u16(1004), None);

        // ConnectionState
        assert_eq!(ConnectionState::OPEN as u8, 0);
        assert_eq!(ConnectionState::CLOSING as u8, 1);
        assert_eq!(ConnectionState::CLOSED as u8, 2);
        assert_eq!(ConnectionState::from_u8(2), Some(ConnectionState::CLOSED));
        assert_eq!(ConnectionState::from_u8(3), None);
    }
}
