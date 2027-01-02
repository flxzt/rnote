use p2d::math::Vector2;

/// Enum that lists the different options for sizing the image
///
/// Either respect the original image size (in pixel or dimensions)
/// for svg, impose a size, or resize based on the viewport/page
#[derive(Debug)]
pub enum ImageSizeOption {
    /// respect the size of the original image (no resizing applied)
    RespectOriginalSize,
    /// Use the given size
    ImposeSize(Vector2),
    /// Resize the image with various constraints
    ResizeImage(ResizeConstraints),
}

#[derive(Debug)]
pub struct ResizeConstraints {
    /// width of a page
    pub width: f64,
    /// height of a page
    pub height: f64,
    /// if the layout has a fixed size vertically
    pub layout_fixed_width: bool,
    /// viewport
    pub max_viewpoint: Option<Vector2>,
    /// resize to the viewport
    pub restrain_to_viewport: bool,
    /// To force elements to not go over borders
    /// maybe enabling that to be on only when borders are active
    /// would be a better idea
    pub respect_borders: bool,
}

/// Calculate where the next border of the page is
/// based on the current `position` and the `size` of
/// the page length
///
/// in conjunction with the ratio min value, may
/// fail if the position is very close to a page border
fn calculate_page_next_limit(position: &f64, size: &f64) -> f64 {
    ((position / size).floor() + 1.0f64) * size
}

/// Helper function to calculate ratios : min ratio for
/// the image to go from `current_position` to `current_size`
/// exactly
fn calculate_fit_ratio(max_position: &f64, current_position: &f64, current_size: &f64) -> f64 {
    (max_position - current_position) / current_size
}

/// Calculate the `ratio` by which to resize the image such that
/// - it stays fully in view
/// - it does not go over a page border when the mode has a fixed
///   width size
///
/// There is an additional constraint when the `respect_border`
/// bool of the `Resize` struct is true. In this case we disallow
/// images to go over to the next page on the right
///
/// `pos_left_top_canvas` is the position of the top-left corner of
/// the image in documents coordinates
pub fn calculate_resize_ratio(
    constraints: ResizeConstraints,
    initial_size_image: Vector2,
    pos_left_top_canvas: Vector2,
) -> f64 {
    let next_page_x = calculate_page_next_limit(&pos_left_top_canvas.x, &constraints.width);
    let next_page_y = calculate_page_next_limit(&pos_left_top_canvas.y, &constraints.height);

    // compile all ratio in a vec
    let ratios = [
        // check that we do not go out of the canvas view in the x direction
        calculate_fit_ratio(
            &constraints.max_viewpoint.unwrap_or(Vector2::splat(1.)).x,
            &pos_left_top_canvas.x,
            &initial_size_image.x,
        ),
        // check that we do not go out of view in the y direction
        calculate_fit_ratio(
            &constraints.max_viewpoint.unwrap_or(Vector2::splat(1.)).y,
            &pos_left_top_canvas.y,
            &initial_size_image.y,
        ),
        // check if we go out of the page on the right on fixed layout
        calculate_fit_ratio(
            &constraints.width,
            &pos_left_top_canvas.x,
            &initial_size_image.x,
        ),
        // check if we have to respect borders
        calculate_fit_ratio(&next_page_y, &pos_left_top_canvas.y, &initial_size_image.y), // vertical border (cut in the y direction)
        calculate_fit_ratio(&next_page_x, &pos_left_top_canvas.x, &initial_size_image.x), // horizontal border (cut in the x direction)
    ];

    let is_provided_viewport = constraints.max_viewpoint.is_some();

    // apply rules
    let apply_ratios = vec![
        is_provided_viewport & constraints.restrain_to_viewport, //canvas in the x direction
        is_provided_viewport & constraints.restrain_to_viewport, //canvas in the y direction
        constraints.layout_fixed_width, //do not go over the page on the right for fixed layout
        constraints.respect_borders,    //do not go over the page on the bottom for all layouts
        constraints.respect_borders,    //do not go over the page on the right for all layouts
    ];

    ratios
        .iter()
        .zip(apply_ratios)
        .filter(|(_, x)| *x)
        .fold(1.0f64, |acc, (x, _)| acc.min(*x))
        .max(1e-15f64) //force the value to be positive as a zero would make transforms crash
}
