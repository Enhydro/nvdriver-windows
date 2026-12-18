use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecError {
    Stream(StreamError),
    Surface(SurfaceError),
    ArenaTooSmall,
    UnsupportedFormat,
    Shader,
}
