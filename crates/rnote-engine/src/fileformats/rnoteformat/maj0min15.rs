// Imports
use crate::fileformats::rnoteformat::maj0min13::RnoteFileMaj0Min13;
use anyhow::anyhow;
use ijson::{IArray, IObject};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RnoteFileMaj0Min15 {
    /// A snapshot of the engine.
    #[serde(rename = "engine_snapshot")]
    pub engine_snapshot: ijson::IValue,
}

impl TryFrom<RnoteFileMaj0Min13> for RnoteFileMaj0Min15 {
    type Error = anyhow::Error;

    fn try_from(mut value: RnoteFileMaj0Min13) -> Result<Self, Self::Error> {
        let engine_snapshot = value
            .engine_snapshot
            .as_object_mut()
            .ok_or(anyhow!("engine snapshot is not a JSON object."))?;

        for comp in engine_snapshot
            .get_mut("stroke_components")
            .ok_or(anyhow!(
                "engine snapshot does not contain 'stroke_components'."
            ))?
            .as_array_mut()
            .ok_or(anyhow!("stroke components is not a JSON array."))?
            .iter_mut()
        {
            let value = comp
                .as_object_mut()
                .ok_or(anyhow!("stroke component is not a JSON object."))?
                .get_mut("value")
                .ok_or(anyhow!("stroke component does not contain 'value'."))?;
            if value.is_null() {
                continue;
            }
            if let Some(shapestroke) = value
                .as_object_mut()
                .ok_or(anyhow!("value is not a JSON object."))?
                .get_mut("shapestroke")
            {
                let shape = shapestroke
                    .as_object_mut()
                    .ok_or(anyhow!("shapestroke is not a JSON object."))?
                    .get_mut("shape")
                    .ok_or(anyhow!("shapestroke does not contain 'shape'."))?;

                if let Some(rect) = shape
                    .as_object_mut()
                    .ok_or(anyhow!("shape is not a JSON object."))?
                    .get_mut("rect")
                {
                    let obj = rect
                        .as_object_mut()
                        .ok_or(anyhow!("rect is not a JSON object."))?;
                    let affine = extract_affine_from_transform(obj)?;
                    obj.insert("affine", affine);
                } else if let Some(ellipse) = shape
                    .as_object_mut()
                    .ok_or(anyhow!("shape is not a JSON object."))?
                    .get_mut("ellipse")
                {
                    let obj = ellipse
                        .as_object_mut()
                        .ok_or(anyhow!("ellipse is not a JSON object."))?;
                    let affine = extract_affine_from_transform(obj)?;
                    obj.insert("affine", affine);
                }
            } else if let Some(textstroke) = value
                .as_object_mut()
                .ok_or(anyhow!("value is not a JSON object."))?
                .get_mut("textstroke")
            {
                let obj = textstroke
                    .as_object_mut()
                    .ok_or(anyhow!("textstroke is not a JSON object."))?;
                let affine = extract_affine_from_transform(obj)?;
                obj.insert("affine", affine);
            } else if let Some(vectorimage) = value
                .as_object_mut()
                .ok_or(anyhow!("value is not a JSON object."))?
                .get_mut("vectorimage")
            {
                let vectorimage = vectorimage
                    .as_object_mut()
                    .ok_or(anyhow!("vectorimage is not a JSON object."))?;
                let rectangle = vectorimage
                    .get_mut("rectangle")
                    .ok_or(anyhow!("vectorimage does not contain 'rectangle'."))?
                    .as_object_mut()
                    .ok_or(anyhow!("rectangle is not a JSON object."))?;
                let cuboid = rectangle
                    .get("cuboid")
                    .ok_or(anyhow!("rectangle does not contain 'cuboid'."))?;
                let cuboid = ijson::from_value::<p2d::shape::Cuboid>(cuboid)?;
                let affine = extract_affine_from_transform(rectangle)?;

                let intrinsic_size = vectorimage
                    .get("intrinsic_size")
                    .ok_or(anyhow!("vectorimage does not contain 'intrinsic_size'."))?;
                let intrinsic_size = ijson::from_value::<p2d::math::Vector2>(intrinsic_size)?;
                vectorimage.insert(
                    "affine",
                    upgrade_image_affine(affine, cuboid.half_extents, intrinsic_size)?,
                );
            } else if let Some(bitmapimage) = value
                .as_object_mut()
                .ok_or(anyhow!("value is not a JSON object."))?
                .get_mut("bitmapimage")
            {
                let bitmapimage = bitmapimage
                    .as_object_mut()
                    .ok_or(anyhow!("bitmapimage is not a JSON object."))?;
                let rectangle = bitmapimage
                    .get_mut("rectangle")
                    .ok_or(anyhow!("bitmapimage does not contain 'rectangle'."))?
                    .as_object_mut()
                    .ok_or(anyhow!("rectangle is not a JSON object."))?;
                let cuboid = rectangle
                    .get("cuboid")
                    .ok_or(anyhow!("rectangle does not contain 'cuboid'."))?;
                let cuboid = ijson::from_value::<p2d::shape::Cuboid>(cuboid)?;
                let affine = extract_affine_from_transform(rectangle)?;

                let image = bitmapimage
                    .get_mut("image")
                    .ok_or(anyhow!("bitmapimage does not contain 'image'."))?
                    .as_object_mut()
                    .ok_or(anyhow!("image is not a JSON object."))?;
                let pixel_width = image
                    .get("pixel_width")
                    .ok_or(anyhow!("image does not contain 'pixel_width'."))?;
                let pixel_width = ijson::from_value::<u32>(pixel_width)?;
                let pixel_height = image
                    .get("pixel_height")
                    .ok_or(anyhow!("image does not contain 'pixel_height'."))?;
                let pixel_height = ijson::from_value::<u32>(pixel_height)?;
                let intrinsic_size =
                    p2d::math::Vector2::new(pixel_width as f64, pixel_height as f64);
                image.insert(
                    "affine",
                    upgrade_image_affine(affine, cuboid.half_extents, intrinsic_size)?,
                );
            }
        }

        Ok(Self {
            engine_snapshot: value.engine_snapshot,
        })
    }
}

/// Extract a "object->transform->(nalgebra-)affine", convert to "(glamx-)affine" and return as IArray.
fn extract_affine_from_transform(obj: &mut IObject) -> anyhow::Result<IArray> {
    let transform = obj
        .remove("transform")
        .ok_or(anyhow!("object does not contain 'transform'."))?;
    let transform = transform
        .as_object()
        .ok_or(anyhow!("transform is not a JSON object."))?;
    let affine = transform
        .get("affine")
        .ok_or(anyhow!("transform does not contain 'affine'."))?
        .as_array()
        .ok_or(anyhow!("affine not an array."))?;
    let new = IArray::from(vec![
        #[allow(clippy::get_first)]
        affine
            .get(0)
            .cloned()
            .ok_or(anyhow!("affine does not have value at index 0"))?,
        affine
            .get(1)
            .cloned()
            .ok_or(anyhow!("affine does not have value at index 1"))?,
        affine
            .get(3)
            .cloned()
            .ok_or(anyhow!("affine does not have value at index 3"))?,
        affine
            .get(4)
            .cloned()
            .ok_or(anyhow!("affine does not have value at index 4"))?,
        affine
            .get(6)
            .cloned()
            .ok_or(anyhow!("affine does not have value at index 6"))?,
        affine
            .get(7)
            .cloned()
            .ok_or(anyhow!("affine does not have value at index 7"))?,
    ]);

    Ok(new)
}

/// Upgrades vector and bitmap image transformations to the new format.
fn upgrade_image_affine(
    affine: IArray,
    half_extents: p2d::math::Vector2,
    intrinsic_size: p2d::math::Vector2,
) -> anyhow::Result<IArray> {
    if intrinsic_size.x == 0. || intrinsic_size.y == 0. {
        return Err(anyhow!("image has intrinsic dimensions [0., 0.]."));
    }

    let affine_get_val = |i| -> anyhow::Result<f64> {
        let value = affine
            .get(i)
            .ok_or(anyhow!("affine does not have value at index {i}"))?;
        Ok(ijson::from_value::<f64>(value)?)
    };
    let (a, b, c, d, tx, ty) = (
        affine_get_val(0)?,
        affine_get_val(1)?,
        affine_get_val(2)?,
        affine_get_val(3)?,
        affine_get_val(4)?,
        affine_get_val(5)?,
    );
    let scale_x = 2.0 * half_extents.x / intrinsic_size.x;
    let scale_y = 2.0 * half_extents.y / intrinsic_size.y;

    Ok(IArray::from(vec![
        a * scale_x,
        b * scale_x,
        c * scale_y,
        d * scale_y,
        tx - a * half_extents.x - c * half_extents.y,
        ty - b * half_extents.y - d * half_extents.y,
    ]))
}
