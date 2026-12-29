pub mod codec;
pub mod protocol {
    pub mod battle;
    pub mod team;
}
mod native_capture;
mod transport;
mod projection;

pub(super) use transport::serve;
