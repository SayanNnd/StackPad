pub struct InstanceUrls {
    pub browser: Option<String>,
    pub expo: Option<String>,
}
pub struct UrlScanner {
    current: InstanceUrls,
}
impl UrlScanner {
    pub fn new(_: Option<String>) -> Self {
        Self {
            current: InstanceUrls {
                browser: None,
                expo: None,
            },
        }
    }
    pub fn current(&self) -> &InstanceUrls {
        &self.current
    }
    pub fn scan(&mut self, _: &str) -> Option<InstanceUrls> {
        None
    }
}
