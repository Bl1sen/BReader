//! Protocol Buffers, as far as extension stores and backups of Mihon need them.

pub enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// Everything in a message, by the numbers of its fields.
pub type Fields<'a> = Vec<(u64, Value<'a>)>;

pub fn fields(mut bytes: &[u8]) -> Option<Fields<'_>> {
    let mut all = Vec::new();
    while !bytes.is_empty() {
        let tag = varint(&mut bytes)?;
        let length = match tag & 7 {
            0 => {
                all.push((tag >> 3, Value::Number(varint(&mut bytes)?)));
                continue;
            }
            1 => 8,
            2 => usize::try_from(varint(&mut bytes)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (field, rest) = bytes.split_at_checked(length)?;
        all.push((tag >> 3, Value::Bytes(field)));
        bytes = rest;
    }
    Some(all)
}

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut number = 0;
    for place in 0..10 {
        let (&first, rest) = bytes.split_first()?;
        *bytes = rest;
        number |= u64::from(first & 127) << (7 * place);
        if first < 128 {
            return Some(number);
        }
    }
    None
}

pub fn every<'a>(fields: &'a Fields<'a>, wanted: u64) -> impl Iterator<Item = &'a [u8]> {
    fields
        .iter()
        .filter_map(move |(number, value)| match value {
            Value::Bytes(bytes) if *number == wanted => Some(*bytes),
            _ => None,
        })
}

pub fn bytes_of<'a>(fields: &'a Fields<'a>, wanted: u64) -> Option<&'a [u8]> {
    every(fields, wanted).last()
}

pub fn text(fields: &Fields<'_>, wanted: u64) -> String {
    let bytes = bytes_of(fields, wanted).unwrap_or_default();
    String::from_utf8_lossy(bytes).trim().to_owned()
}

pub fn number(fields: &Fields<'_>, wanted: u64) -> u64 {
    let all = fields.iter().rev();
    all.filter(|f| f.0 == wanted)
        .find_map(|(_, value)| match value {
            Value::Number(number) => Some(*number),
            Value::Bytes(_) => None,
        })
        .unwrap_or(0)
}

/// Whole numbers that are listed, whether one by one or packed together.
pub fn numbers(fields: &Fields<'_>, wanted: u64) -> Vec<u64> {
    let mut all = Vec::new();
    for (_, value) in fields.iter().filter(|f| f.0 == wanted) {
        match value {
            Value::Number(number) => all.push(*number),
            Value::Bytes(bytes) => {
                let mut bytes = *bytes;
                while let Some(number) = varint(&mut bytes) {
                    all.push(number);
                }
            }
        }
    }
    all
}

pub fn float(fields: &Fields<'_>, wanted: u64) -> Option<f32> {
    let bytes = bytes_of(fields, wanted)?;
    Some(f32::from_le_bytes(bytes.try_into().ok()?))
}

#[cfg(test)]
pub mod tests {
    pub fn field(number: u64, bytes: &[u8]) -> Vec<u8> {
        let mut all = Vec::new();
        for mut n in [number << 3 | 2, bytes.len() as u64] {
            while n > 127 {
                all.push(n as u8 | 128);
                n >>= 7;
            }
            all.push(n as u8);
        }
        [all, bytes.to_vec()].concat()
    }
}
