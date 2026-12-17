use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ICPointerRelative {
    pub dx: f32,
    pub dy: f32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ICKeyPress {
    pub code: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "input_type")]
pub enum InputCommand {
    #[serde(rename = "pointer_relative")]
    PointerRelative(ICPointerRelative),

    #[serde(rename = "key_press")]
    KeyPress(ICKeyPress),
}
