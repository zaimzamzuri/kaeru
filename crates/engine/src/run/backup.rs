//! What is different when a job makes a new date of a backup: it is compared with the last one, everything that did not change
//! only gets a name in the new one, and the date counts when all of it is there and its list is written.

use super::*;
use crate::scan::{is_marked, mark, named};
use crate::shelf::{About, Base, Entry, Head, Shelf, Source, remove_tree};
use std::sync::Arc;

pub struct Shelving {
    shelf: Shelf,
    /// The last date, or the one that is restored.
    pub base: Option<Arc<Base>>,
}

impl Shelving {
    pub fn of(job: &Job, target: &Path, roots: &[PathBuf]) -> Option<Shelving> {
        let folder = match job.work {
            // <backup>\.kaeru\new
            Work::Backup => target.parent()?.parent()?,
            Work::Restore => roots.first()?,
            _ => return None,
        };
        Some(Shelving { shelf: Shelf::at(folder), base: None })
    }
}

/// A file that gets a name in the new date and is not copied.
struct Link {
    /// Where its bytes are.
    from: PathBuf,
    to: PathBuf,
    /// Its line in the last list, or its item.
    of: Of,
    done: Option<io::Result<()>>,
}

#[derive(Clone, Copy)]
enum Of {
    Line(usize),
    Item(usize),
    /// An older version of something that could not be read.
    Older(usize),
}

fn under(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

impl Runner<'_> {
    fn shelf(&self) -> Result<Shelf, End> {
        self.shelf.as_ref().map(|s| s.shelf.clone()).ok_or(End::Broken("This is no backup.".into()))
    }

    /// The backup drive said no.
    fn no_shelf(&self, e: &io::Error) -> End {
        let side = if self.job.work == Work::Backup { Side::Target } else { Side::Source };
        match self.judge(side, None, e) {
            Fate::Lost(side) => self.lost(side, None),
            Fate::Full => End::Space(1 << 20),
            Fate::Note(..) if e.kind() == io::ErrorKind::InvalidData => End::Broken(e.to_string()),
            Fate::Note(note, _) => End::Broken(format!("The backup folder cannot be used. {} ({e})", note.explain())),
        }
    }

    /// Makes the backup ready and reads its last date. False: this very run came to its end already.
    pub(super) fn begin_with_backup(&mut self) -> Result<bool, End> {
        let shelf = self.shelf()?;
        let bad = |e: io::Error| self.no_shelf(&e);
        self.live.show("", 0, Phase::Looking);
        if self.job.work == Work::Restore {
            let (head, entries) = shelf.read(&self.job.plan.date).map_err(bad)?;
            self.shelf = Some(Shelving { shelf, base: Some(Arc::new(Base::new(head, entries))) });
            return Ok(true);
        }
        let sources: Vec<Source> =
            (self.job.roots.iter()).map(|r| Source { name: r.name.clone(), path: r.from.shown() }).collect();
        let plan = &self.job.plan;
        let about = shelf.about().map_err(bad)?;
        let damaged = about.as_ref().map_or(Vec::new(), |a| a.damaged.clone());
        match about {
            Some(about) if about.token != plan.token => {
                return Err(End::Broken(format!("Another backup is in {}.", shelf.folder.display())));
            }
            Some(about) if about.sources == sources && about.name == plan.name => shelf.begin().map_err(bad)?,
            about => {
                shelf.begin().map_err(bad)?;
                let (made, pinned) = about.map_or((plan.at, Vec::new()), |a| (a.made, a.pinned));
                let (token, name, computer) = (plan.token.clone(), plan.name.clone(), platform::computer());
                shelf
                    .set_about(&About {
                        kaeru: 0,
                        token,
                        name,
                        computer,
                        sources: sources.clone(),
                        made,
                        pinned,
                        damaged: damaged.clone(),
                    })
                    .map_err(bad)?;
            }
        }
        shelf.settle().map_err(bad)?;
        let dates = shelf.dates().map_err(bad)?;
        if let Some(mine) = dates.iter().find(|d| d.run == self.job.token) {
            self.job.plan.made = mine.date.clone();
            self.store.set_plan(self.job.id, &self.job.plan)?;
            return Ok(false);
        }
        let mut base = None;
        if self.job.scanned {
            // It goes on after an end in the middle. The marks belong to exactly this date.
            let date = &self.job.plan.date;
            match dates.iter().any(|d| d.date == *date).then(|| shelf.read(date)) {
                Some(Ok((head, entries))) => base = Some(Base::new(head, entries)),
                None if date.is_empty() => {}
                _ => self.job.scanned = false,
            }
        }
        if !self.job.scanned {
            for date in &dates {
                match shelf.read(&date.date) {
                    Ok((head, entries)) => {
                        base = Some(Base::new(head, entries));
                        break;
                    }
                    Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                        self.tell("list", &format!("The list of {} is damaged, so an older date is used.", date.date))?;
                    }
                    Err(e) => return Err(self.no_shelf(&e)),
                }
            }
            self.job.plan.date = base.as_ref().map_or(String::new(), |b| b.head.date.clone());
            self.job.plan.at = crate::store::now();
            self.store.set_plan(self.job.id, &self.job.plan)?;
        }
        if let Some(base) = &mut base {
            base.damaged = damaged.iter().filter_map(|sum| unhex(sum)).collect();
        }
        self.shelf = Some(Shelving { shelf, base: base.map(Arc::new) });
        Ok(true)
    }

    /// The folder of a file. In a backup it may only be a line in the last list up to now.
    pub(super) fn make_way(&mut self, item: &Item) -> Result<(), End> {
        let to = self.to(item);
        let Some(folder) = to.parent().filter(|f| !self.made.contains(*f)) else { return Ok(()) };
        match std::fs::create_dir_all(long(folder)) {
            Ok(()) => drop(self.made.insert(folder.into())),
            // The file itself will say what is wrong.
            Err(e) => {
                if let Fate::Lost(side) = self.judge(Side::Target, None, &e) {
                    return Err(self.lost(side, None));
                }
            }
        }
        Ok(())
    }

    fn everything(&self) -> Result<Vec<Item>, End> {
        let mut out: Vec<Item> = Vec::new();
        loop {
            let page = self.store.after(self.job.id, out.last().map_or(0, |i| i.id))?;
            if page.is_empty() {
                return Ok(out);
            }
            out.extend(page);
        }
    }

    /// All copies are there. False: something of the last date was missing, and is copied now.
    pub(super) fn put_together(&mut self) -> Result<bool, End> {
        let shelf = self.shelf()?;
        let base = self.shelf.as_ref().and_then(|s| s.base.clone());
        let old: &[Entry] = base.as_ref().map_or(&[], |b| &b.entries);
        let base_date = base.as_ref().map_or("", |b| b.head.date.as_str());
        let (mut lines, _) = self.store.same(self.job.id)?;
        let mut items = self.everything()?;
        self.live.show("", 0, Phase::Arranging);

        // What becomes of every file.
        let mut list: Vec<Entry> = Vec::new();
        let mut links: Vec<Link> = Vec::new();
        let mut head = Head {
            token: self.job.plan.token.clone(),
            at: self.job.plan.at,
            run: self.job.token.clone(),
            computer: platform::computer(),
            sources: self.job.roots.iter().map(|r| Source { name: r.name.clone(), path: r.from.shown() }).collect(),
            ..Head::default()
        };
        let mut changed = base.is_none();
        let mut taken: HashSet<String> = HashSet::new();
        // Folders that could not be looked into. What was in them is not gone, it is only not known.
        let mut unknown: Vec<(String, Note)> = Vec::new();
        for (n, item) in items.iter().enumerate() {
            let full = named(&self.job.roots[item.root].name, &item.path);
            let mut entry = Entry::new(full.clone(), item.kind == ItemKind::Folder, &item.stamp);
            entry.key = item.source_key.clone();
            let before = base.as_ref().and_then(|b| b.find(&full));
            match (item.kind, item.state) {
                (ItemKind::Folder, ItemState::Failed) => {
                    entry.note = item.note;
                    head.missed += u64::from(before.is_none());
                    unknown.push((full.to_lowercase(), item.note.unwrap_or(Note::Denied)));
                }
                (ItemKind::Folder, _) => changed |= before.is_none(),
                (_, ItemState::Done) => {
                    (entry.sum, changed) = (item.sum, true);
                    (head.new_files, head.new_bytes) = (head.new_files + 1, head.new_bytes + item.stamp.size);
                }
                (_, ItemState::Same) => {
                    entry.sum = item.sum;
                    if let Some((_, from)) = item.origin.as_ref().and_then(|o| base.as_ref()?.find(o)) {
                        changed |= from.path != full;
                        let place = shelf.place(base_date, from);
                        entry.held = Some(from.held.clone().unwrap_or((base_date.into(), from.path.clone())));
                        links.push(Link { from: place, to: self.to(item), of: Of::Item(n), done: None });
                    } else {
                        changed = true;
                        (head.new_files, head.new_bytes) = (head.new_files + 1, head.new_bytes + item.stamp.size);
                    }
                }
                (_, ItemState::Skipped) => (entry.note, entry.size) = (item.note, 0),
                (_, ItemState::Failed | ItemState::Busy) => {
                    let why = item.note.unwrap_or(Note::Other);
                    head.missed += u64::from(before.is_none_or(|(_, e)| !e.folder));
                    match before {
                        Some((line, e)) if e.sum.is_some() => {
                            entry = Entry { note: Some(why), ..e.clone() };
                            entry.old = Some(e.old.clone().unwrap_or(base_date.into()));
                            entry.held = Some(e.held.clone().unwrap_or((base_date.into(), e.path.clone())));
                            head.older += 1;
                            links.push(Link {
                                from: shelf.place(base_date, e),
                                to: shelf.new_one().join(&e.path),
                                of: Of::Older(line),
                                done: None,
                            });
                        }
                        // A whole source is not there.
                        Some((_, e)) if e.folder => {
                            entry = Entry { note: Some(why), ..e.clone() };
                            unknown.push((full.to_lowercase(), why));
                        }
                        _ => (entry.note, entry.size) = (Some(why), 0),
                    }
                }
                _ => return Err(End::Broken(format!("{full} was not looked after."))),
            }
            taken.insert(full.to_lowercase());
            list.push(entry);
        }
        for (line, e) in old.iter().enumerate() {
            let same = is_marked(&lines, line);
            let path = e.path.to_lowercase();
            if !same && taken.contains(&path) {
                continue;
            }
            let lost = if same { None } else { unknown.iter().find(|(f, _)| under(&path, f)).map(|(_, why)| *why) };
            if !same && lost.is_none() {
                // It is not there any more, or it is left out from now on.
                if e.is_there() {
                    (head.gone, changed) = (head.gone + u64::from(!e.folder), true);
                }
                continue;
            }
            let mut entry = e.clone();
            if e.sum.is_some() {
                entry.held = Some(e.held.clone().unwrap_or((base_date.into(), e.path.clone())));
                let of = if same { Of::Line(line) } else { Of::Older(line) };
                links.push(Link { from: shelf.place(base_date, e), to: shelf.new_one().join(&e.path), of, done: None });
            }
            if let Some(why) = lost
                && !e.folder
            {
                (entry.old, entry.note) = (Some(e.old.clone().unwrap_or(base_date.into())), Some(why));
                (head.missed, head.older) = (head.missed + 1, head.older + 1);
            }
            list.push(entry);
        }
        if !changed {
            // The last date says all there is to say.
            let go_on = || !self.live.control.stopped();
            remove_tree(&shelf.new_one(), &go_on).map_err(|e| self.no_shelf(&e))?;
            return Ok(true);
        }

        // Names for everything that is on this drive already.
        let second_names = links.is_empty() || shelf.links();
        self.live.show("", links.len() as u64, Phase::Arranging);
        if second_names {
            self.link_all(&mut links)?;
            for entry in &mut list {
                entry.held = None;
            }
        } else {
            for link in &mut links {
                link.done = Some(look(&link.from).map(drop));
            }
        }
        let mut again: Vec<Item> = Vec::new();
        let mut lost: HashSet<String> = HashSet::new();
        for link in links {
            let Some(Err(e)) = link.done else { continue };
            if let Fate::Lost(side) = self.judge(Side::Target, None, &e) {
                return Err(self.lost(side, None));
            }
            match link.of {
                // Too many names for one file, or somebody removed it from the backup: the original is still there.
                Of::Line(line) => {
                    mark(&mut lines, line, false);
                    if let Some(item) = self.anew(&old[line]) {
                        again.push(item);
                    }
                }
                Of::Item(n) => {
                    let item = &mut items[n];
                    (item.state, item.origin, item.sum) = (ItemState::Waiting, None, None);
                    item.decision = Some(Decision::Replace);
                    self.store.save(&[item])?;
                    again.push(item.clone());
                }
                Of::Older(line) => drop(lost.insert(old[line].path.to_lowercase())),
            }
        }
        if !again.is_empty() {
            let kept = (0..old.len()).filter(|n| is_marked(&lines, *n) && !old[*n].folder);
            let count = kept.fold(Count::default(), |c, n| Count { files: c.files + 1, bytes: c.bytes + old[n].size });
            self.store.set_same(self.job.id, &lines, count)?;
            self.store.add_items(self.job.id, &again.into_iter().filter(|i| i.id == 0).collect::<Vec<_>>())?;
            *self.live.tally.lock().unwrap() = self.store.tally(self.job.id)?;
            return Ok(false);
        }
        for entry in list.iter_mut().filter(|e| e.old.is_some()) {
            if lost.contains(&entry.path.to_lowercase()) {
                (entry.sum, entry.held, entry.old, entry.size) = (None, None, None, 0);
                head.older = head.older.saturating_sub(1);
            }
        }
        self.sum_up(&shelf, &mut list)?;
        if !self.is_whole(&shelf, &list)? {
            return Ok(false);
        }
        for entry in list.iter().filter(|e| e.folder && e.note.is_none()) {
            // On drives without second names only folders with something in them are there.
            let folder = shelf.new_one().join(&entry.path);
            if second_names {
                std::fs::create_dir_all(long(&folder)).map_err(|e| self.no_shelf(&e))?;
            }
            let _ = platform::set_folder_times(&folder, &entry.stamp());
        }
        let files = list.iter().filter(|e| e.sum.is_some());
        (head.files, head.bytes) = files.fold((0, 0), |(n, b), e| (n + 1, b + e.size));
        head.date = shelf.free_date(head.at);
        breaks::here("arranged");
        shelf.write(&head, &list).map_err(|e| self.no_shelf(&e))?;
        breaks::here("list written");
        shelf.publish(&head.date).map_err(|e| self.no_shelf(&e))?;
        breaks::here("date listed");
        // What was damaged is there once more.
        if base.as_ref().is_some_and(|b| !b.damaged.is_empty()) {
            let again: HashSet<String> =
                items.iter().filter(|i| i.state == ItemState::Done).filter_map(|i| i.sum).map(|s| hex(&s)).collect();
            if let Ok(Some(mut about)) = shelf.about() {
                about.damaged.retain(|d| !again.contains(d));
                shelf.set_about(&about).map_err(|e| self.no_shelf(&e))?;
            }
        }
        self.job.plan.made = head.date;
        self.store.set_plan(self.job.id, &self.job.plan)?;
        Ok(true)
    }

    /// Something of the last list that has to be copied after all.
    fn anew(&self, entry: &Entry) -> Option<Item> {
        let within = |r: &Root| {
            let rest = entry.path.strip_prefix(&r.name)?;
            if rest.is_empty() { Some("") } else { rest.strip_prefix('\\') }
        };
        let (root, path) = self.job.roots.iter().enumerate().find_map(|(n, r)| Some((n, within(r)?)))?;
        Some(Item {
            id: 0,
            root,
            path: path.into(),
            kind: ItemKind::File,
            stamp: entry.stamp(),
            state: ItemState::Waiting,
            durable: 0,
            source_key: None,
            part_key: None,
            last: None,
            decision: Some(Decision::Replace),
            note: None,
            detail: None,
            sum: None,
            origin: None,
        })
    }

    fn link_all(&mut self, links: &mut [Link]) -> Result<(), End> {
        let folders: HashSet<PathBuf> = links.iter().filter_map(|l| l.to.parent().map(PathBuf::from)).collect();
        for folder in folders {
            std::fs::create_dir_all(long(&folder)).map_err(|e| self.no_shelf(&e))?;
        }
        let (workers, mut at) = (self.workers(), 0);
        for some in links.chunks_mut(512) {
            if self.live.control.stopped() {
                return Err(End::Stopped);
            }
            side_by_side(workers, some, |link| link.done = Some(give_second_name(&link.from, &link.to)));
            at += some.len() as u64;
            self.live.at(at);
            breaks::here("linked");
        }
        Ok(())
    }

    /// Files from a run that did not come to its end are whole, but nobody knows their checksums yet.
    fn sum_up(&mut self, shelf: &Shelf, list: &mut [Entry]) -> Result<(), End> {
        for entry in list.iter_mut().filter(|e| !e.folder && e.sum.is_none() && e.note.is_none()) {
            let path = shelf.new_one().join(&entry.path);
            self.live.show(&entry.path, entry.size, Phase::Checking);
            let summed =
                open_to_read(&path, Way::Direct).map_err(|e| Trouble::Io(Side::Target, e)).and_then(|(f, way)| {
                    let live = self.live;
                    copy::sum(&f, way, entry.size, &mut self.buffers, &live.control, &|at| live.at(at))
                });
            match summed {
                Ok(sum) => entry.sum = Some(sum),
                Err(Trouble::Stopped) => return Err(End::Stopped),
                Err(Trouble::Io(_, e)) => return Err(self.no_shelf(&e)),
                Err(_) => return Err(End::Broken(format!("{} in the new backup is not whole.", entry.path))),
            }
        }
        Ok(())
    }

    /// Looks once more whether everything is there, and removes what does not belong there. False: something was missing.
    fn is_whole(&mut self, shelf: &Shelf, list: &[Entry]) -> Result<bool, End> {
        let mut wanted: HashMap<String, u64> = (list.iter())
            .filter(|e| e.sum.is_some() && e.held.is_none())
            .map(|e| (e.path.to_lowercase(), e.size))
            .collect();
        let mut folders: HashSet<String> = list.iter().filter(|e| e.folder).map(|e| e.path.to_lowercase()).collect();
        for path in wanted.keys() {
            folders.extend(path.match_indices('\\').map(|(at, _)| path[..at].to_string()));
        }
        let bad = |e: io::Error| self.no_shelf(&e);
        let go_on = || !self.live.control.stopped();
        let (root, mut open) = (shelf.new_one(), vec![String::new()]);
        std::fs::create_dir_all(long(&root)).map_err(bad)?;
        while let Some(folder) = open.pop() {
            if !go_on() {
                return Err(End::Stopped);
            }
            for entry in std::fs::read_dir(long(&root.join(&folder))).map_err(bad)? {
                let entry = entry.map_err(bad)?;
                let (name, meta) = (entry.file_name(), entry.metadata().map_err(bad)?);
                let path = if folder.is_empty() {
                    name.to_string_lossy().into_owned()
                } else {
                    format!("{folder}\\{}", name.to_string_lossy())
                };
                let (there, low) = (root.join(&folder).join(&name), path.to_lowercase());
                if meta.is_dir() {
                    if folders.contains(&low) {
                        open.push(path);
                    } else {
                        remove_tree(&there, &go_on).map_err(bad)?;
                    }
                    continue;
                }
                // What a folder says about a file with several names can be old. The file itself knows better.
                let size = |want: u64| meta.len() == want || look(&there).is_ok_and(|s| s.size == want);
                match wanted.get(&low) {
                    Some(want) if size(*want) => drop(wanted.remove(&low)),
                    _ => std::fs::remove_file(long(&there))
                        .or_else(|_| platform::unlock(&there).and_then(|()| std::fs::remove_file(long(&there))))
                        .map_err(bad)?,
                }
            }
        }
        if wanted.is_empty() {
            return Ok(true);
        }
        // Somebody took them away while the backup was made.
        let mut again = Vec::new();
        for mut item in self.everything()?.into_iter().filter(|i| i.kind == ItemKind::File) {
            if wanted.contains_key(&named(&self.job.roots[item.root].name, &item.path).to_lowercase()) {
                (item.state, item.origin, item.sum, item.durable) = (ItemState::Waiting, None, None, 0);
                item.decision = Some(Decision::Replace);
                again.push(item);
            }
        }
        self.store.save(&again.iter().collect::<Vec<_>>())?;
        *self.live.tally.lock().unwrap() = self.store.tally(self.job.id)?;
        Ok(false)
    }
}

/// One more name for a file. If the name is there from before a crash, that is as good.
fn give_second_name(from: &Path, to: &Path) -> io::Result<()> {
    match std::fs::hard_link(long(from), long(to)) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if platform::key_of(from)? == platform::key_of(to)? {
                return Ok(());
            }
            let _ = platform::unlock(to);
            std::fs::remove_file(long(to))?;
            std::fs::hard_link(long(from), long(to))
        }
        other => other,
    }
}
