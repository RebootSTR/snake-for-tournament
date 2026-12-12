use serde::Deserialize;
use snake_battle::api::{Battlesnake, Board, Coord};
use snake_battle::geometry::Direction;

#[derive(Deserialize)]
pub struct Details {
    pub id: String,
    pub board: String,
    pub frames: Vec<Frame>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Frame {
    pub turn: u32,
    pub food: Vec<Xy>,
    pub snakes: Vec<FrameSnake>,
}

#[derive(Deserialize, Clone, Copy)]
pub struct Xy {
    #[serde(rename = "X")]
    pub x: i32,
    #[serde(rename = "Y")]
    pub y: i32,
}

impl From<Xy> for Coord {
    fn from(c: Xy) -> Self {
        Coord::new(c.x, c.y)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct FrameSnake {
    #[serde(rename = "ID")]
    pub id: String,
    pub name: String,
    pub body: Vec<Xy>,
    pub health: i32,
    pub death: Option<Death>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Death {
    pub cause: String,
    pub turn: u32,
    pub eliminated_by: String,
}

impl FrameSnake {
    pub fn to_api(&self) -> Battlesnake {
        let body: Vec<Coord> = self.body.iter().map(|&c| c.into()).collect();
        Battlesnake {
            id: self.id.clone(),
            name: self.name.clone(),
            health: self.health,
            head: body[0],
            length: body.len(),
            body,
            squad: String::new(),
        }
    }
}

impl Frame {
    pub fn board(&self, width: i32, height: i32) -> Board {
        Board {
            width,
            height,
            food: self.food.iter().copied().map(Coord::from).collect(),
            hazards: Vec::new(),
            snakes: self
                .snakes
                .iter()
                .filter(|s| s.death.is_none())
                .map(FrameSnake::to_api)
                .collect(),
        }
    }
}

pub fn direction(from: Coord, to: Coord) -> Option<Direction> {
    Direction::ALL.into_iter().find(|&dir| from.step(dir) == to)
}
