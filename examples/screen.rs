use pickweave::{
    editor::{paint::Painter, ui::Ui},
    shared::Shared,
};
use std::sync::Arc;
fn main() {
    std::fs::create_dir_all("work").unwrap();
    let mut ui = Ui::new(Arc::new(Shared::new()));
    ui.set_dpi_scale(1.5);
    let mut p = Painter::default();
    p.paint(&ui);
    p.canvas.to_rgba().save_png("work/PickWeave.png").unwrap();
}
