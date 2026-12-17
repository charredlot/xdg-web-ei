use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ICPointerRelative {
    pub dx: f32,
    pub dy: f32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum ICMouseButton {
    Left,
    Right,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ICPointerClick {
    button: ICMouseButton,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ICKeyPress {
    pub code: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ICScroll {
    pub dy: f32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "input_type")]
pub enum InputCommand {
    #[serde(rename = "pointer_relative")]
    PointerRelative(ICPointerRelative),

    #[serde(rename = "pointer_click")]
    PointerClick(ICPointerClick),

    #[serde(rename = "key_press")]
    KeyPress(ICKeyPress),

    #[serde(rename = "scroll")]
    Scroll(ICScroll),
}

impl From<ICPointerRelative> for InputCommand {
    fn from(cmd: ICPointerRelative) -> Self {
        InputCommand::PointerRelative(cmd)
    }
}

impl From<ICPointerClick> for InputCommand {
    fn from(cmd: ICPointerClick) -> Self {
        InputCommand::PointerClick(cmd)
    }
}

impl From<ICKeyPress> for InputCommand {
    fn from(cmd: ICKeyPress) -> Self {
        InputCommand::KeyPress(cmd)
    }
}

impl From<ICScroll> for InputCommand {
    fn from(cmd: ICScroll) -> Self {
        InputCommand::Scroll(cmd)
    }
}
