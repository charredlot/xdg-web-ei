use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct InputCommand {
    input_type: String,
    dx: Option<f32>,
    dy: Option<f32>,
}
