//! The command line keeps pixels that don't fit in memory on the scratch disk, as the app does. A
//! test program of its own: the scratch disk is a setting of the whole process.

#[test]
fn the_command_line_uses_the_scratch_disk() {
    let was_off = !lienzo_raster::spill::enabled();
    let scratch = lienzo_cli::use_scratch_disk();
    assert!(was_off && lienzo_raster::spill::enabled());
    drop(scratch);
}
