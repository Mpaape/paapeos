//! The figures of the network, of the room there is, of a day and of what can
//! be reached.

use super::*;

impl Whole<'_, '_, '_> {
    pub(super) fn links(&mut self, figure: &Figure) {
        let Figure::Links {
            nodes,
            links,
            received,
            sent,
            disagree,
        } = figure
        else {
            return;
        };
        if !(received.is_empty() && sent.is_empty()) {
            let w = self.w.saturating_sub(16).min(60);
            mirrored(self.pen, (self.x, self.y, w, 7), received, sent);
            rates(
                self.pen,
                self.x + w + 2,
                self.y + 1,
                4,
                received,
                sent,
                self.look,
            );
            self.y += 8;
        }
        let long = names(nodes.iter().map(|node| &node.name), 18) + 4;
        let rate = |node: &Node| {
            let to = |link: &&Link| link.to == node.id;
            links.iter().find(to).map(|link| (link.rate, link.state))
        };
        let most = nodes
            .iter()
            .filter_map(|node| rate(node)?.0)
            .fold(0.0, f64::max);
        for node in nodes.iter().filter(|node| node.role != NodeRole::Outside) {
            let (rate, path) = rate(node).unwrap_or((None, None));
            let mut sign = Sign::of(node.state).max(Sign::of(path));
            if disagree.contains(&node.id) {
                sign = sign.max(Sign::Attention);
            }
            let name = match node.count {
                Some(count) if count > 1 => format!("{} ({count})", node.name),
                _ => node.name.clone(),
            };
            self.name(&name, long, sign);
            let (x, w) = (self.x + long + 2, 24);
            match (sign, rate) {
                (Sign::Stopped, _) => {
                    self.pen.meter(x, self.y, w, None, None);
                    let style = sign.style(self.pen.theme);
                    self.pen.set(x + w / 2, self.y, '×', style);
                }
                (_, Some(rate)) => {
                    // A path that carries something is never nothing.
                    let length = share(rate, most).sqrt().max(0.04);
                    self.pen.length(x, self.y, w, length, Ink::Along, false);
                    let text = per_second(rate, self.look);
                    self.muted(x + w + 2, self.y, &text);
                }
                (_, None) => {}
            }
            self.y += 1;
        }
    }

    pub(super) fn store(&mut self, pools: &[Pool], devices: &[DeviceGroup]) {
        let long = names(pools.iter().map(|pool| &pool.name), 14) + 2;
        let most = pools.iter().map(|pool| pool.capacity).max().unwrap_or(1);
        let room = self.w.saturating_sub(long + 20).min(50);
        for pool in pools {
            self.name(&pool.name, long, pooled(pool));
            let x = self.x + long + 2;
            let w = pool_width(pool, most, room);
            pool_bar(self.pen, x, self.y, w, pool);
            let values = [("size", free(pool, self.look))];
            let values = values
                .each_ref()
                .map(|(name, value)| (*name, value.as_str()));
            let text = self.look.texts.fill("tui.figure.free", &values);
            self.pen.strong(x + room + 2, self.y, &text, 16);
            self.y += 1;
            if let Some(before) = pool.before {
                self.pen.tick(x, self.y, w, before / 100.0, '╵');
                self.y += 1;
            }
            let kinds: Vec<String> = pool
                .parts
                .iter()
                .filter(|part| !part.name.is_empty())
                .map(|part| {
                    let size = format::bytes(self.look.texts.lang(), part.bytes);
                    format!("{} {size}", clean(&part.name))
                })
                .collect();
            if !kinds.is_empty() {
                self.muted(x, self.y, &kinds.join(" · "));
                self.y += 1;
            }
            self.y += 1;
        }
        let long = names(devices.iter().map(|group| &group.machine), 14) + 2;
        for group in devices {
            self.name(&group.machine, long, Sign::Fine);
            let all: Vec<_> = group
                .devices
                .iter()
                .map(|one| Sign::of(one.state).cell(self.pen.theme))
                .collect();
            let x = self.x + long + 2;
            let rows = self.pen.things(x, self.y, 34, 2, &all);
            let least = group.devices.iter().filter_map(|one| one.life);
            let least = least.fold(f64::INFINITY, f64::min);
            if least.is_finite() {
                let life = format::percent(least * 100.0);
                let text = self
                    .look
                    .texts
                    .fill("tui.figure.life", &[("percent", &life)]);
                self.muted(x + 36, self.y, &text);
            }
            self.y += rows.max(1);
        }
    }

    pub(super) fn spans(&mut self, now: u64, spans: &[Span]) {
        let long = names(spans.iter().map(|span| &span.name), 24) + 2;
        for span in spans.iter().rev() {
            self.thing(1);
            let lasting = lasts(span);
            let role = if lasting { Role::Bad } else { Role::Muted };
            let style = self.role(role);
            let mark = if lasting { '×' } else { '✓' };
            self.pen.set(self.x, self.y, mark, style);
            let x = self.x + 2;
            if lasting {
                self.pen.strong(x, self.y, &clean(&span.name), long);
            } else {
                self.pen.text(x, self.y, &clean(&span.name), style, long);
            }
            let to = span.to.unwrap_or(now);
            let text = lasted(to.saturating_sub(span.from));
            self.pen.text(x + long, self.y, &text, style, 8);
            let from = self.look.time(span.from);
            let when = match span.to {
                Some(to) => format!("{from} – {}", self.look.time(to)),
                None => from,
            };
            self.muted(x + long + 9, self.y, &when);
            self.y += 1;
        }
    }

    pub(super) fn reach(&mut self, things: &[Reached], refused: &[u64]) {
        let all: Vec<_> = things.iter().map(|one| reach_cell(one, self.pen)).collect();
        self.y += self.pen.things(self.x, self.y, self.w.min(60), 2, &all) + 1;
        let texts = self.look.texts;
        for thing in things.iter().filter(|thing| open(thing)) {
            self.thing(1);
            self.pen
                .set(self.x, self.y, '▲', self.pen.theme.role(Role::Warn));
            let name = clean(&thing.name);
            let end = self.pen.strong(self.x + 2, self.y, &name, 20);
            let how = match thing.reach {
                Extent::Outside => "tui.reach.open",
                _ => "tui.reach.beyond",
            };
            self.muted(end + 2, self.y, &texts.t(how));
            self.y += 1;
        }
        let outside = |one: &Reached| one.measured && one.reach == Extent::Outside;
        type Is<'f> = &'f dyn Fn(&Reached) -> bool;
        let groups: [(&str, Is<'_>); 5] = [
            ("tui.reach.declared", &|one| outside(one) && one.declared),
            ("tui.reach.vpn", &|one| {
                one.measured && one.reach == Extent::Vpn && !open(one)
            }),
            ("tui.reach.network", &|one| {
                one.measured && one.reach == Extent::Network
            }),
            ("tui.reach.server", &|one| {
                one.measured && one.reach == Extent::Server
            }),
            ("tui.reach.unread", &|one| {
                !one.measured || one.reach == Extent::Unknown
            }),
        ];
        let long = groups
            .iter()
            .map(|(key, _)| count(width(&texts.t(key))))
            .max()
            .unwrap_or(0);
        for (key, is) in groups {
            let of: Vec<&Reached> = things.iter().filter(|one| is(one)).collect();
            let Some(first) = of.first() else { continue };
            let (c, style) = reach_cell(first, self.pen);
            self.pen.set(self.x, self.y, c, style);
            self.muted(self.x + 2, self.y, &texts.t(key));
            let all: Vec<String> = of.iter().map(|one| clean(&one.name)).collect();
            let plain = self.role(Role::Plain);
            let left = self.x + 4 + long;
            let room = (self.x + self.w).saturating_sub(left);
            self.pen.text(left, self.y, &all.join(", "), plain, room);
            self.y += 1;
        }
        let refused: u64 = refused.iter().sum();
        if refused > 0 {
            let text = texts.count("tui.reach.refused", refused);
            self.muted(self.x + 2, self.y, &text);
            self.y += 1;
        }
    }
}
