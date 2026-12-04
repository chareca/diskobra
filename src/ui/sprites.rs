//! Small pictures of square cells: the hat and the eye of the snake, and the types of files.

use super::pixels::BLACK;
use super::skin::Skin;
use eframe::egui::*;

/// A picture: one text for each row. A point is an empty cell.
pub type Sprite = &'static [&'static str];

const HAT: Sprite = &[
    "..........hhhh....hhhh........",
    ".........hHHHHh..hHHHHh.......",
    ".........HHHHHHhhHHHHHHh......",
    "........hHHHHHHHHHHHHHHH......",
    "........HHHHHHHHHHHHHHHHh.....",
    "........HHHHHHHHHHHHHHHHH.....",
    "........HHHHHHHHHHHHHHHHH.....",
    ".......RRRRRRRRRRRRRRRRRR.....",
    ".......rrrrrrrrrrrrrrrrrr.....",
    "hh.....HHHHHHHHHHHHHHHHHH.....",
    ".hhhhHHHHHHHHHHHHHHHHHHHHHhhh.",
    "...HHHHHHHHHHHHHHHHHHHHHHHHHHH",
    ".......dddddddddddddddddddddHH",
];

/// The brim cuts the eye. It becomes lower to the front.
const EYE: Sprite = &["oWo.......", ".oWWWWo...", "..oWWWWWWo", "....ooWWWo"];

/// The gear of the settings, and the gear after one step.
pub const GEAR: Sprite = &[
    ".......###.......",
    ".......###.......",
    "...#...###...#...",
    "..#############..",
    "...###########...",
    "...###########...",
    "...####...####...",
    "######.....######",
    "######.....######",
    "######.....######",
    "...####...####...",
    "...###########...",
    "...###########...",
    "..#############..",
    "...#...###...#...",
    ".......###.......",
    ".......###.......",
];
pub const GEAR_TURNED: Sprite = &[
    "....###...###....",
    "....###...###....",
    "....#########....",
    "....#########....",
    "#################",
    "#################",
    "#######...#######",
    "..####.....####..",
    "..####.....####..",
    "..####.....####..",
    "#######...#######",
    "#################",
    "#################",
    "....#########....",
    "....#########....",
    "....###...###....",
    "....###...###....",
];

/// The content is only in the cloud.
pub const CLOUD: Sprite =
    &["....###.....", "..##...#....", ".#......###.", "#..........#", "#..........#", ".##########."];

/// The icons of the settings.
pub const HAT_ICON: Sprite = &[
    "....##.##....",
    "...#######...",
    "...#######...",
    "...#######...",
    "...#######...",
    "#...........#",
    "#############",
    ".###########.",
];
pub const LENS_ICON: Sprite = &[
    "..####.....",
    ".#....#....",
    "#......#...",
    "#......#...",
    "#......#...",
    "#......#...",
    ".#....#....",
    "..######...",
    "......###..",
    ".......###.",
    "........##.",
];
pub const SCREEN_ICON: Sprite = &[
    "#############",
    "#...........#",
    "#.##........#",
    "#...#.......#",
    "#.##..###...#",
    "#...........#",
    "#############",
    ".....###.....",
    "...#######...",
];
pub const LOCK_ICON: Sprite = &[
    "...###...",
    "..#...#..",
    ".#.....#.",
    ".#.....#.",
    "#########",
    "#########",
    "####.####",
    "####.####",
    "#########",
    "#########",
];
pub const INFO_ICON: Sprite = &[
    "...#####...",
    "..#.....#..",
    ".#...#...#.",
    "#.........#",
    "#....#....#",
    "#....#....#",
    "#....#....#",
    ".#...#...#.",
    "..#.....#..",
    "...#####...",
];
pub const CROSS: Sprite = &[
    "#.......#",
    ".#.....#.",
    "..#...#..",
    "...#.#...",
    "....#....",
    "...#.#...",
    "..#...#..",
    ".#.....#.",
    "#.......#",
];

/// The types of files, with their color.
const FILES: [(Color32, Sprite); 15] = [
    // Image
    (
        Color32::from_rgb(110, 220, 170),
        &[
            "ooooooooooooo",
            "o-----------o",
            "o-ww--------o",
            "o-ww--------o",
            "o-------#---o",
            "o------###--o",
            "o--#--#####-o",
            "o-#########-o",
            "o###########o",
            "ooooooooooooo",
        ],
    ),
    // PDF
    (
        Color32::from_rgb(255, 92, 84),
        &[
            "oooooooooo...",
            "o--------oo..",
            "o--------ooo.",
            "o-----------o",
            "#############",
            "#ww#ww##wwww#",
            "#ww#w#w#w####",
            "#w##w#w#ww###",
            "#w##ww##w####",
            "#############",
            "o-----------o",
            "ooooooooooooo",
        ],
    ),
    // Text
    (
        Color32::from_rgb(226, 226, 232),
        &[
            "ooooooooo..",
            "o-------oo.",
            "o-------ooo",
            "o---------o",
            "o-#######-o",
            "o---------o",
            "o-#####---o",
            "o---------o",
            "o-#######-o",
            "o---------o",
            "o-####----o",
            "o---------o",
            "ooooooooooo",
        ],
    ),
    // Code
    (
        Color32::from_rgb(120, 170, 255),
        &[
            "ooooooooooooooo",
            "owowowooooooooo",
            "o-------------o",
            "o---#---#--#--o",
            "o--#----#---#-o",
            "o-#----#-----#o",
            "o--#---#----#-o",
            "o---#-#----#--o",
            "o-------------o",
            "ooooooooooooooo",
        ],
    ),
    // Compiled program
    (
        Color32::from_rgb(140, 255, 130),
        &[
            "ooooooooooooooo",
            "o-------------o",
            "o-##----------o",
            "o--##---------o",
            "o---##--------o",
            "o--##---------o",
            "o-##---#####--o",
            "o-------------o",
            "ooooooooooooooo",
        ],
    ),
    // Video
    (
        Color32::from_rgb(190, 130, 255),
        &[
            "ooooooooooooooo",
            "o-o---------o-o",
            "ooo--##-----ooo",
            "o-o--####---o-o",
            "ooo--######-ooo",
            "o-o--####---o-o",
            "ooo--##-----ooo",
            "o-o---------o-o",
            "ooooooooooooooo",
        ],
    ),
    // Audio
    (
        Color32::from_rgb(255, 130, 200),
        &[
            "....########",
            "....########",
            "....#......#",
            "....#......#",
            "....#......#",
            "....#......#",
            "....#......#",
            ".####...####",
            "#####..#####",
            "#####..#####",
            ".###....###.",
        ],
    ),
    // Archive
    (
        Color32::from_rgb(255, 196, 84),
        &[
            "ooooooooooo",
            "o---#w----o",
            "o---w#----o",
            "o---#w----o",
            "o---w#----o",
            "o---#w----o",
            "o--####---o",
            "o--#--#---o",
            "o--####---o",
            "o---------o",
            "ooooooooooo",
        ],
    ),
    // App
    (
        Color32::from_rgb(96, 190, 255),
        &[
            "..########..",
            ".##########.",
            "#####ww#####",
            "#####ww#####",
            "####w##w####",
            "####w##w####",
            "###wwwwww###",
            "###w####w###",
            "##ww####ww##",
            "############",
            ".##########.",
            "..########..",
        ],
    ),
    // Disk image
    (
        Color32::from_rgb(206, 214, 232),
        &[
            "....#####....",
            "..#########..",
            ".####ww#####.",
            ".###ww######.",
            "#####ooo#####",
            "#####o.o#####",
            "#####ooo#####",
            ".######ww###.",
            ".#####ww####.",
            "..#########..",
            "....#####....",
        ],
    ),
    // Spreadsheet
    (
        Color32::from_rgb(90, 220, 110),
        &[
            "ooooooooooooo",
            "o###o###o###o",
            "ooooooooooooo",
            "o---o---o---o",
            "ooooooooooooo",
            "o---o-#-o---o",
            "ooooooooooooo",
            "o---o---o-#-o",
            "ooooooooooooo",
        ],
    ),
    // Font
    (
        Color32::from_rgb(255, 224, 170),
        &[
            "############",
            "#####..#####",
            "##...##...##",
            ".....##.....",
            ".....##.....",
            ".....##.....",
            ".....##.....",
            ".....##.....",
            ".....##.....",
            "....####....",
            "..########..",
        ],
    ),
    // Database
    (
        Color32::from_rgb(90, 226, 226),
        &[
            "..#######..",
            "###########",
            "o#########o",
            "o--#####--o",
            "o---------o",
            "##-------##",
            "o#########o",
            "o---------o",
            "##-------##",
            "o#########o",
            "o---------o",
            "..ooooooo..",
        ],
    ),
    // Folder
    (
        Color32::from_rgb(120, 200, 255),
        &[
            ".#####.......",
            "#######......",
            "#############",
            "#wwwwwwwwwww#",
            "#############",
            "#############",
            "#############",
            "#############",
            "#############",
            ".###########.",
        ],
    ),
    // Key or certificate
    (
        Color32::from_rgb(255, 214, 90),
        &["..####.......", ".##..##......", "##....#######", "##....#######", ".##..##..#.##", "..####...#.##"],
    ),
];

/// Draws a picture. `side` is the size of a cell, and `at` the corner of the picture.
fn draw(mesh: &mut Mesh, sprite: Sprite, at: Pos2, side: f32, mirror: bool, color: impl Fn(u8) -> Color32) {
    for (y, row) in sprite.iter().enumerate() {
        for (x, &key) in row.as_bytes().iter().enumerate().filter(|(_, key)| **key != b'.') {
            let x = if mirror { row.len() - 1 - x } else { x };
            let min = at + vec2(x as f32, y as f32) * side;
            mesh.add_colored_rect(Rect::from_min_size(min, Vec2::splat(side)), color(key));
        }
    }
}

/// Draws a picture around its center.
pub fn icon(ui: &Ui, sprite: Sprite, center: Pos2, side: f32, color: impl Fn(u8) -> Color32) {
    let px = 1.0 / ui.pixels_per_point();
    let side = (side / px).round().max(1.0) * px;
    let corner = center - vec2(sprite[0].len() as f32, sprite.len() as f32) * side / 2.0;
    let mut mesh = Mesh::default();
    draw(&mut mesh, sprite, ((corner.to_vec2() / px).round() * px).to_pos2(), side, false, color);
    ui.painter().add(mesh);
}

/// The head of the snake.
#[derive(Clone, Copy)]
pub struct Head {
    pub at: Pos2,
    /// The radius of the head.
    pub size: f32,
    /// The direction of the head.
    pub way: Vec2,
    /// How near the next ray is, from 0 to 1.
    pub charge: f32,
    /// The color of the body at the head.
    pub body: Color32,
}

impl Head {
    fn side(&self, px: f32) -> f32 {
        (self.size * 0.1 / px).round().max(1.0) * px
    }

    fn front(&self) -> f32 {
        if self.way.x < 0.0 { -1.0 } else { 1.0 }
    }

    /// The place of the eye. The rays start here.
    pub fn eye(&self) -> Pos2 {
        self.at + vec2(0.2 * self.front(), 0.06) * self.size
    }
}

/// The hat of the detective, and its shadow on the body. `cells` are the cells of the head.
pub fn detective(ui: &Ui, head: Head, skin: &Skin, cells: &[Rect]) {
    let px = 1.0 / ui.pixels_per_point();
    let side = head.side(px);
    let snap = |at: Pos2| ((at.to_vec2() / px).round() * px).to_pos2();
    let mirror = head.front() < 0.0;
    let mut mesh = Mesh::default();
    let deep = |part: f32| head.body.lerp_to_gamma(Color32::from_rgb(26, 8, 16), part);

    // The shadow is a dark tone of the body, so its cells stay visible around the eye.
    let brim = head.at.y - 0.22 * head.size;
    for cell in cells.iter().filter(|cell| cell.bottom() >= brim - side) {
        let below = ((cell.center().y - brim) / side).max(0.0);
        let shadow = 0.82 * (1.0 - (below / 11.0).powi(2)).max(0.0);
        mesh.add_colored_rect(*cell, deep(0.72).gamma_multiply(shadow));
    }
    let corner = snap(head.eye() - vec2(EYE[0].len() as f32, EYE.len() as f32) * side / 2.0);
    // A dark line around the eye, so that it is sharp on a light body.
    for way in [Vec2::LEFT, Vec2::RIGHT, Vec2::UP, Vec2::DOWN] {
        draw(&mut mesh, EYE, corner + way * side, side, mirror, |_| deep(0.86));
    }
    draw(&mut mesh, EYE, corner, side, mirror, |key| match key {
        b'W' => skin.eye.lerp_to_gamma(Color32::from_rgb(255, 254, 246), 0.94),
        _ => skin.eye.lerp_to_gamma(Color32::WHITE, 0.7 * head.charge),
    });
    let hat = pos2(head.at.x - 15.0 * side, brim - 12.0 * side);
    draw(&mut mesh, HAT, snap(hat), side, mirror, |key| match key {
        b'h' => skin.hat.lerp_to_gamma(Color32::from_rgb(255, 222, 206), 0.38),
        b'H' => skin.hat,
        b'R' => Color32::from_rgb(206, 44, 34),
        b'r' => Color32::from_rgb(146, 26, 28),
        // The light of the body comes from below.
        _ => skin.hat.lerp_to_gamma(BLACK, 0.3).lerp_to_gamma(head.body, 0.3),
    });
    ui.painter().add(mesh);
}

/// A file that moves to the left behind the snake.
pub struct File {
    /// The layer and the number of the file.
    pub key: (u32, i64),
    pub center: Pos2,
    /// The size of a cell.
    pub side: f32,
    /// The radius of a bubble around the file.
    pub radius: f32,
    pub tint: Color32,
    sprite: Sprite,
}

impl File {
    /// `light` is 1 for the full color.
    pub fn draw(&self, mesh: &mut Mesh, light: f32, alpha: f32) {
        let size = vec2(self.sprite[0].len() as f32, self.sprite.len() as f32) * self.side;
        draw(mesh, self.sprite, self.center - size / 2.0, self.side, false, |key| {
            let color = match key {
                b'w' => self.tint.lerp_to_gamma(Color32::WHITE, 0.75),
                b'o' => self.tint.lerp_to_gamma(BLACK, 0.35),
                b'-' => self.tint.lerp_to_gamma(BLACK, 0.86),
                _ => self.tint,
            };
            BLACK.lerp_to_gamma(color, light).gamma_multiply(alpha)
        });
    }
}

/// The files that are visible now. `way` is the distance that they moved. A larger window shows more files, not larger
/// ones. `snake` is the size of the head: next to a small snake, the files are also small.
pub fn files(rect: Rect, way: f32, snake: f32, px: f32) -> Vec<File> {
    let scale = (snake / 48.0).clamp(0.6, 1.0);
    let mut files = Vec::new();
    // The far files are smaller and slower.
    for (layer, side, space, speed) in [(1_u32, 2.5, 196.0, 0.45), (2, 4.0, 178.0, 1.0)] {
        let (side, space) = ((side * scale / px).round() * px, space * scale);
        let moved = way * speed;
        let first = (moved / space) as i64 - 1;
        for i in first..first + (rect.width() / space) as i64 + 4 {
            // A number that looks random, but stays the same for this file.
            let seed = (i as u32).wrapping_mul(2_654_435_761).wrapping_add(layer.wrapping_mul(40_503));
            let seed = (seed ^ seed >> 15).wrapping_mul(2_246_822_519);
            let part = |shift: u32| (seed >> shift & 255) as f32 / 255.0;
            let kind = i.rem_euclid(FILES.len() as i64) as usize * 4 + layer as usize * 7;
            let (tint, sprite) = FILES[kind % FILES.len()];
            let size = vec2(sprite[0].len() as f32, sprite.len() as f32) * side;
            let radius = size.length() / 2.0 + 2.0 * side;
            // The bubble must also be in the rectangle.
            let lanes = [0.08, 0.64, 0.32, 0.92, 0.48, 0.18, 0.78];
            let lane = (lanes[i.rem_euclid(7) as usize] + 0.07 * part(8)).min(1.0);
            let x = rect.left() + i as f32 * space - moved + part(0) * space * 0.3;
            let y = rect.top() + 20.0 + radius + (rect.height() - 24.0 - 2.0 * radius) * lane;
            let corner = ((vec2(x, y) - size / 2.0) / px).round() * px;
            files.push(File { key: (layer, i), center: (corner + size / 2.0).to_pos2(), side, radius, tint, sprite });
        }
    }
    files
}
