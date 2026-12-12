//! JSON 取值與設值，不用索引運算子。/ Reading and writing JSON without the index operator.

use serde_json::Value;

/// `.at(key)`：缺了（或型別不對）回 `null`，跟 `value["key"]` / `value[0]` 的結果一樣——`clippy::indexing_slicing`
/// 分不出 JSON 的索引（不會 panic）與陣列的索引（會），所以全專案都寫 `.at(…)`。
/// `.put(key, value)`：物件就設欄位，`null` 先變成空物件；其他型別不動它（索引運算子在這裡會 panic）。
/// `.at(key)`: a missing key (or the wrong kind of value) is `null`, exactly what `value["key"]` / `value[0]` give;
/// `clippy::indexing_slicing` cannot tell JSON's index (never panics) from a slice's (does), so the whole project
/// writes `.at(…)`. `.put(key, value)`: an object gets the field, `null` becomes an empty object first; any other kind
/// of value is left alone, where the index operator panics.
pub trait JsonAt {
    fn at<I: serde_json::value::Index>(&self, index: I) -> &Value;
    fn put(&mut self, key: &str, value: Value);
}

impl JsonAt for Value {
    fn at<I: serde_json::value::Index>(&self, index: I) -> &Value {
        static NULL: Value = Value::Null;
        self.get(index).unwrap_or(&NULL)
    }

    fn put(&mut self, key: &str, value: Value) {
        if self.is_null() {
            *self = Value::Object(serde_json::Map::new());
        }
        if let Some(map) = self.as_object_mut() {
            map.insert(key.to_string(), value);
        }
    }
}
