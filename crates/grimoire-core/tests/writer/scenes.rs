//! What the writer does on a page to split a scene in two or join two. Only the
//! test of the whole desk has more than one scene.

use super::writer::hunt::Dice;
use super::writer::model::{Fault, Place};
use super::writer::page::{Hands, Page};

impl<H: Hands> Page<'_, H> {
    /// The cursor goes somewhere, and stays there.
    pub fn stand_somewhere(&mut self, dice: &mut Dice) -> Result<Option<Place>, Fault> {
        let Some(at) = self.somewhere(dice) else {
            return Ok(None);
        };
        self.go(at, dice)?;
        Ok(Some(at))
    }

    /// Everything after the cursor's place is cut, for a scene of its own.
    pub fn cut_rest(&mut self, dice: &mut Dice) -> Result<bool, Fault> {
        let Some(a) = self.somewhere(dice) else {
            return Ok(false);
        };
        self.cut_from(a, dice)
    }

    pub fn cut_all(&mut self, dice: &mut Dice) -> Result<bool, Fault> {
        self.cut_from((0, 0), dice)
    }

    fn cut_from(&mut self, a: Place, dice: &mut Dice) -> Result<bool, Fault> {
        let last = self.scene.now.len() - 1;
        let end = (last, self.scene.now[last].letters.len());
        if a == end {
            return Ok(false);
        }
        let Some((a, b)) = self.select(a, end, dice)? else {
            return Ok(false);
        };
        let was = self.scene.now.clone();
        self.take(a, b, true)?;
        Ok(self.scene.now != was)
    }

    /// What was cut goes after everything that's here.
    pub fn paste_at_the_end(&mut self, dice: &mut Dice) -> Result<bool, Fault> {
        let last = self.scene.now.len() - 1;
        let end = (last, self.scene.now[last].letters.len());
        if self.clip.is_empty() {
            return Ok(false);
        }
        self.go(end, dice)?;
        let mut want = self.edit(end);
        let was = self.scene.now.clone();
        self.put(" after everything", &mut want)?;
        Ok(self.scene.now != was)
    }
}
