#include "stackpad/store.hpp"

#include <nlohmann/json.hpp>
#include <sodium.h>

#include <algorithm>
#include <cstdlib>
#include <atomic>
#include <fstream>
#include <set>
#include <stdexcept>

#define WIN32_LEAN_AND_MEAN
#include <windows.h>

namespace stackpad {
namespace {
using json = nlohmann::json;
constexpr std::uint64_t ops = 2, mem = 67'108'864;
constexpr size_t maxStoreBytes = 64 * 1024 * 1024;
constexpr size_t maxCipherHexBytes = 32 * 1024 * 1024;
constexpr char marker[] = "StackPad vault verifier v1";
constexpr char verifyAd[] = "StackPad verifier v1";

StoreError error(StoreErrorKind kind) { return {kind, {}, {}}; }
StoreError error(StoreErrorKind kind, std::error_code cause) { return {kind, cause, {}}; }
std::string utf8(const std::filesystem::path& p) {
    auto s = p.u8string();
    return {reinterpret_cast<const char*>(s.data()), s.size()};
}
std::filesystem::path path(const std::string& s) {
    std::u8string value; value.reserve(s.size());
    for(unsigned char c:s) value.push_back(static_cast<char8_t>(c));
    return std::filesystem::path(value);
}
std::string hex(const unsigned char* p, size_t n) {
    static constexpr char digits[] = "0123456789abcdef";
    std::string out(n * 2, '0');
    for (size_t i = 0; i < n; ++i) { out[2*i] = digits[p[i] >> 4]; out[2*i+1] = digits[p[i] & 15]; }
    return out;
}
bool unhex(const std::string& s, unsigned char* p, size_t n) {
    if (s.size() != n * 2) return false;
    for (size_t i = 0; i < n; ++i) {
        auto digit = [](char c) -> int { if (c >= '0' && c <= '9') return c-'0'; if (c >= 'a' && c <= 'f') return c-'a'+10; return -1; };
        int a=digit(s[2*i]), b=digit(s[2*i+1]); if (a<0 || b<0) return false;
        p[i]=static_cast<unsigned char>((a<<4)|b);
    }
    return true;
}
json instanceJson(const Instance& i) {
    return {{"id",i.id},{"name",i.name},{"workingDir",utf8(i.workingDir)},
        {"stack",static_cast<int>(i.stack)},{"executable",utf8(i.command.executable)},
        {"args",i.command.args},{"flags",i.flags},{"manualUrl",i.manualUrl}};
}
Instance readInstance(const json& j) {
    Instance i;
    i.id=j.at("id").get<std::string>(); i.name=j.at("name").get<std::string>();
    i.workingDir=path(j.at("workingDir").get<std::string>());
    int stack=j.at("stack").get<int>(); if(stack<0||stack>3) throw std::invalid_argument("stack");
    i.stack=static_cast<DetectedStack>(stack); i.command.executable=path(j.at("executable").get<std::string>());
    i.command.args=j.at("args").get<std::vector<std::string>>(); i.flags=j.at("flags").get<std::vector<std::string>>();
    if(!j.at("manualUrl").is_null()) i.manualUrl=j.at("manualUrl").get<std::string>();
    return i;
}
json projectJson(const Project& p) {
    json instances=json::array();
    for(const auto& i:p.instances) instances.push_back(instanceJson(i));
    return {{"id",p.id},{"name",p.name},{"root",utf8(p.root)},{"instances",instances},
        {"lastRun",p.lastRun ? json(p.lastRun->time_since_epoch().count()) : json(nullptr)}};
}
Project readProject(const json& j) {
    Project p; p.id=j.at("id").get<std::string>(); p.name=j.at("name").get<std::string>();
    p.root=path(j.at("root").get<std::string>());
    if(!j.at("lastRun").is_null()) p.lastRun=std::chrono::sys_seconds{std::chrono::seconds{j.at("lastRun").get<std::int64_t>()}};
    for(const auto& v:j.at("instances")) p.instances.push_back(readInstance(v));
    return p;
}
json envelope() { return {{"schemaVersion",1},{"vault",nullptr},{"projects",json::array()}}; }
bool valid(const Project& p) {
    if(p.id.empty()) return false;
    std::set<std::string> ids;
    for(const auto& i:p.instances) if(i.id.empty() || !ids.insert(i.id).second) return false;
    return true;
}
std::string aad(const ProjectId& p,const InstanceId& i) {
    std::string out{"StackPad\0environment\0v1\0",24};
    auto append=[&](std::string_view part) {
        auto n=static_cast<std::uint64_t>(part.size());
        for(int shift=56;shift>=0;shift-=8) out.push_back(static_cast<char>(n>>shift));
        out.append(part);
    };
    append(p); append(i); return out;
}
std::map<std::string,std::string> parseEnvironment(const std::string& plain) {
    auto values=json::parse(plain);
    if(!values.is_object()) throw std::invalid_argument("environment");
    std::map<std::string,std::string> out;
    for(auto it=values.begin();it!=values.end();++it)
        out.emplace(it.key(),std::move(it.value().get_ref<std::string&>()));
    return out;
}
bool encrypt(const unsigned char* key,const std::string& plain,const std::string& ad,json& out) {
    std::array<unsigned char,crypto_aead_xchacha20poly1305_ietf_NPUBBYTES> nonce{};
    randombytes_buf(nonce.data(),nonce.size());
    std::string cipher(plain.size()+crypto_aead_xchacha20poly1305_ietf_ABYTES,'\0'); unsigned long long n=0;
    if(crypto_aead_xchacha20poly1305_ietf_encrypt(reinterpret_cast<unsigned char*>(cipher.data()),&n,
        reinterpret_cast<const unsigned char*>(plain.data()),plain.size(),
        reinterpret_cast<const unsigned char*>(ad.data()),ad.size(),nullptr,nonce.data(),key)!=0) return false;
    cipher.resize(static_cast<size_t>(n)); out={{"nonce",hex(nonce.data(),nonce.size())},{"ciphertext",hex(reinterpret_cast<unsigned char*>(cipher.data()),cipher.size())}};
    sodium_memzero(cipher.data(),cipher.size()); return true;
}
bool decrypt(const unsigned char* key,const json& record,const std::string& ad,std::string& plain) {
    std::array<unsigned char,24> nonce{}; const auto ns=record.at("nonce").get<std::string>(), cs=record.at("ciphertext").get<std::string>();
    if(!unhex(ns,nonce.data(),nonce.size()) || cs.size()%2 || cs.size()<32 || cs.size()>maxCipherHexBytes) return false;
    std::string cipher(cs.size()/2,'\0'); if(!unhex(cs,reinterpret_cast<unsigned char*>(cipher.data()),cipher.size())) return false;
    plain.resize(cipher.size()); unsigned long long n=0;
    bool ok=crypto_aead_xchacha20poly1305_ietf_decrypt(reinterpret_cast<unsigned char*>(plain.data()),&n,nullptr,
        reinterpret_cast<unsigned char*>(cipher.data()),cipher.size(),reinterpret_cast<const unsigned char*>(ad.data()),ad.size(),nonce.data(),key)==0;
    sodium_memzero(cipher.data(),cipher.size());
    if(!ok) { sodium_memzero(plain.data(),plain.size()); plain.clear(); return false; }
    plain.resize(static_cast<size_t>(n)); return true;
}
bool verifyVault(const json& vault,const unsigned char* key,const std::array<std::uint8_t,16>& expectedSalt) {
    try {
        std::array<unsigned char,16> salt{};
        if(vault.at("algorithm")!="argon2id13" || vault.at("opslimit")!=ops ||
            vault.at("memlimit")!=mem || !unhex(vault.at("salt").get<std::string>(),salt.data(),salt.size()) ||
            salt!=expectedSalt) return false;
        std::string proof;
        bool valid=decrypt(key,vault.at("verifier"),verifyAd,proof) && proof==marker;
        sodium_memzero(proof.data(),proof.size());
        return valid;
    } catch(...) { return false; }
}
std::expected<json,StoreError> load(const std::filesystem::path& file) {
    if(file.empty()) return std::unexpected(error(StoreErrorKind::Io));
    std::error_code ec;
    if(!std::filesystem::exists(file,ec)) {
        if(ec) return std::unexpected(error(StoreErrorKind::Io));
        return envelope();
    }
    auto invalid = [&](StoreErrorKind kind) -> std::expected<json,StoreError> {
        static std::atomic_uint64_t sequence{};
        for(unsigned attempt=0;attempt<100;++attempt) {
            auto backup=file;
            backup += ".bak-"+std::to_string(GetCurrentProcessId())+"-"+std::to_string(GetTickCount64())+"-"+std::to_string(sequence++);
            ec.clear();
            if(!std::filesystem::copy_file(file,backup,std::filesystem::copy_options::none,ec)) {
                if(ec==std::errc::file_exists) continue;
                return std::unexpected(error(StoreErrorKind::Io));
            }
            auto result=error(kind); result.backup=std::move(backup);
            return std::unexpected(std::move(result));
        }
        return std::unexpected(error(StoreErrorKind::Io));
    };
    try {
        auto size=std::filesystem::file_size(file,ec);
        if(ec) return std::unexpected(error(StoreErrorKind::Io));
        if(size>maxStoreBytes) return invalid(StoreErrorKind::CorruptFile);
        std::ifstream in(file,std::ios::binary);
        if(!in) return std::unexpected(error(StoreErrorKind::Io));
        json j; in>>j;
        if(in.bad()) return std::unexpected(error(StoreErrorKind::Io));
        if(!j.is_object() || !j.contains("schemaVersion") || !j.contains("vault") || !j.contains("projects")) return invalid(StoreErrorKind::CorruptFile);
        if(!j["schemaVersion"].is_number_integer() || j["schemaVersion"].is_number_unsigned() && j["schemaVersion"].get<std::uint64_t>()>INT64_MAX) return invalid(StoreErrorKind::CorruptFile);
        if(j["schemaVersion"].get<std::int64_t>()!=1) return invalid(StoreErrorKind::UnsupportedVersion);
        if(!j["projects"].is_array() || j["projects"].size()>10000) return invalid(StoreErrorKind::CorruptFile);
        if(!j["vault"].is_null() && (!j["vault"].is_object() ||
            !j["vault"].contains("algorithm") || !j["vault"].contains("opslimit") ||
            !j["vault"].contains("memlimit") || !j["vault"].contains("salt") ||
            !j["vault"].contains("verifier") || !j["vault"]["algorithm"].is_string() ||
            !j["vault"]["opslimit"].is_number_unsigned() || !j["vault"]["memlimit"].is_number_unsigned() ||
            !j["vault"]["salt"].is_string() || !j["vault"]["verifier"].is_object() ||
            !j["vault"]["verifier"].contains("nonce") || !j["vault"]["verifier"].contains("ciphertext") ||
            !j["vault"]["verifier"]["nonce"].is_string() || !j["vault"]["verifier"]["ciphertext"].is_string()))
            return invalid(StoreErrorKind::CorruptFile);
        std::set<std::string> projectIds;
        bool hasEnvironmentRecords=false;
        for(const auto& p:j["projects"]) {
            if(!p.is_object() || !p.contains("metadata") || !p.contains("environments") ||
                !p["metadata"].is_object() || !p["environments"].is_object()) return invalid(StoreErrorKind::CorruptFile);
            auto metadata=readProject(p["metadata"]);
            if(!valid(metadata) || !projectIds.insert(metadata.id).second) return invalid(StoreErrorKind::CorruptFile);
            std::set<std::string> instanceIds;
            for(const auto& instance:metadata.instances) instanceIds.insert(instance.id);
            for(auto it=p["environments"].begin();it!=p["environments"].end();++it) {
                hasEnvironmentRecords=true;
                if(!instanceIds.contains(it.key()) || !it.value().is_object() ||
                   !it.value().contains("nonce") || !it.value().contains("ciphertext") ||
                   !it.value()["nonce"].is_string() || !it.value()["ciphertext"].is_string() ||
                   it.value()["nonce"].get<std::string>().size()!=48 ||
                   it.value()["ciphertext"].get<std::string>().size()<64 ||
                   it.value()["ciphertext"].get<std::string>().size()>maxCipherHexBytes ||
                   it.value()["ciphertext"].get<std::string>().size()%2) return invalid(StoreErrorKind::CorruptFile);
            }
        }
        if(hasEnvironmentRecords && j["vault"].is_null()) return invalid(StoreErrorKind::CorruptFile);
        return j;
    } catch(const nlohmann::json::exception&) { return invalid(StoreErrorKind::CorruptFile); }
      catch(const std::invalid_argument&) { return invalid(StoreErrorKind::CorruptFile); }
      catch(const std::out_of_range&) { return invalid(StoreErrorKind::CorruptFile); }
}
std::error_code save(const std::filesystem::path& file,const json& j) {
    if(file.empty()) return std::make_error_code(std::errc::invalid_argument);
    static std::atomic_uint64_t sequence{};
    std::error_code ec;
    if(!file.parent_path().empty()) std::filesystem::create_directories(file.parent_path(),ec);
    if(ec) return ec;
    auto s=j.dump();
    if(s.size()>maxStoreBytes) return std::make_error_code(std::errc::file_too_large);
    std::filesystem::path tmp;
    HANDLE handle=INVALID_HANDLE_VALUE;
    for(unsigned attempt=0;attempt<100;++attempt) {
        tmp=file;
        tmp += ".tmp-"+std::to_string(GetCurrentProcessId())+"-"+std::to_string(GetTickCount64())+"-"+std::to_string(sequence++);
        handle=CreateFileW(tmp.c_str(),GENERIC_WRITE,0,nullptr,CREATE_NEW,FILE_ATTRIBUTE_NORMAL,nullptr);
        if(handle!=INVALID_HANDLE_VALUE) break;
        const auto code=GetLastError();
        if(code!=ERROR_FILE_EXISTS && code!=ERROR_ALREADY_EXISTS)
            return {static_cast<int>(code),std::system_category()};
    }
    if(handle==INVALID_HANDLE_VALUE) return std::make_error_code(std::errc::file_exists);
    auto cleanup=[&](std::error_code cause) {
        std::error_code closeError;
        if(handle!=INVALID_HANDLE_VALUE) {
            if(!CloseHandle(handle)) {
                const auto code=GetLastError();
                closeError={static_cast<int>(code),std::system_category()};
            }
            handle=INVALID_HANDLE_VALUE;
        }
        std::error_code removeError;
        std::filesystem::remove(tmp,removeError);
        // Prefer a failed removal: it can leave encrypted temporary data behind.
        return removeError ? removeError : closeError ? closeError : cause;
    };
    size_t offset=0;
    while(offset<s.size()) {
        DWORD written=0;
        const auto count=static_cast<DWORD>(std::min<size_t>(s.size()-offset,MAXDWORD));
        if(!WriteFile(handle,s.data()+offset,count,&written,nullptr)) {
            const auto code=GetLastError();
            return cleanup({static_cast<int>(code),std::system_category()});
        }
        if(written==0) return cleanup(std::make_error_code(std::errc::io_error));
        offset+=written;
    }
    if(!FlushFileBuffers(handle)) {
        const auto code=GetLastError();
        return cleanup({static_cast<int>(code),std::system_category()});
    }
    if(!CloseHandle(handle)) {
        const auto code=GetLastError();
        handle=INVALID_HANDLE_VALUE;
        return cleanup({static_cast<int>(code),std::system_category()});
    }
    handle=INVALID_HANDLE_VALUE;
    if(!MoveFileExW(tmp.c_str(),file.c_str(),MOVEFILE_REPLACE_EXISTING)) {
        const auto code=GetLastError();
        return cleanup({static_cast<int>(code),std::system_category()});
    }
    return {};
}
}

ProjectStore::ProjectStore() {
    wchar_t* appdata=nullptr; size_t size=0;
    if(_wdupenv_s(&appdata,&size,L"APPDATA")==0 && appdata && *appdata)
        file_=std::filesystem::path(appdata)/L"stackpad"/L"projects.json";
    free(appdata);
}
ProjectStore::ProjectStore(std::filesystem::path file):file_(std::move(file)) {}
ProjectStore::~ProjectStore(){ lock(); }
bool ProjectStore::isUnlocked() const noexcept { return unlocked_; }
void ProjectStore::lock() noexcept {
    sodium_memzero(key_.data(),key_.size()); sodium_memzero(pendingSalt_.data(),pendingSalt_.size());
    unlocked_=false; vaultInitialized_=false;
}
std::expected<void,StoreError> ProjectStore::unlock(std::string_view pass) {
    lock(); if(pass.empty() || sodium_init()<0) return std::unexpected(error(StoreErrorKind::CryptoFailure));
    auto data=load(file_); if(!data) return std::unexpected(data.error());
    try {
        if((*data)["vault"].is_null()) {
            randombytes_buf(pendingSalt_.data(),pendingSalt_.size());
            if(crypto_pwhash(key_.data(),key_.size(),pass.data(),pass.size(),pendingSalt_.data(),ops,mem,crypto_pwhash_ALG_ARGON2ID13)!=0) { lock(); return std::unexpected(error(StoreErrorKind::CryptoFailure)); }
            vaultInitialized_=false;
        } else {
            const auto& v=(*data)["vault"];
            if(v.at("algorithm")!="argon2id13" || v.at("opslimit")!=ops || v.at("memlimit")!=mem)
                return std::unexpected(error(StoreErrorKind::CorruptFile));
            std::array<unsigned char,16> salt{}; if(!unhex(v.at("salt").get<std::string>(),salt.data(),salt.size())) return std::unexpected(error(StoreErrorKind::CorruptFile));
            if(crypto_pwhash(key_.data(),key_.size(),pass.data(),pass.size(),salt.data(),ops,mem,crypto_pwhash_ALG_ARGON2ID13)!=0) {
                lock(); return std::unexpected(error(StoreErrorKind::CryptoFailure));
            }
            pendingSalt_=salt;
            if(!verifyVault(v,key_.data(),pendingSalt_)) {
                lock(); return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
            }
            vaultInitialized_=true;
        }
        unlocked_=true; return {};
    } catch(...) { lock(); return std::unexpected(error(StoreErrorKind::CorruptFile)); }
}
std::expected<std::vector<ProjectSummary>,StoreError> ProjectStore::list() const {
    auto data=load(file_); if(!data) return std::unexpected(data.error());
    try { std::vector<ProjectSummary> out; for(const auto& j:(*data)["projects"]) {
        auto p=readProject(j.at("metadata")); ProjectSummary s{std::move(p),{}};
        for(auto& i:s.project.instances) { bool has=j.at("environments").contains(i.id); i.environment.clear(); s.hasSavedOverrides[i.id]=has; }
        out.push_back(std::move(s));
    } return out; } catch(...) { return std::unexpected(error(StoreErrorKind::CorruptFile)); }
}
std::expected<std::vector<Project>,StoreError> ProjectStore::listUnlocked() const {
    if(!unlocked_) return std::unexpected(error(StoreErrorKind::VaultLocked));
    auto data=load(file_); if(!data) return std::unexpected(data.error());
    try {
        if(!vaultInitialized_ && (*data)["vault"].is_null()) {
            std::vector<Project> out;
            for(const auto& j:(*data)["projects"]) {
                if(!j["environments"].empty())
                    return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
                out.push_back(readProject(j.at("metadata")));
            }
            return out;
        }
        if(!vaultInitialized_ || (*data)["vault"].is_null()) return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
        if(!verifyVault((*data)["vault"],key_.data(),pendingSalt_))
            return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
        std::vector<Project> out; for(const auto& j:(*data)["projects"]) {
        auto p=readProject(j.at("metadata")); const auto& envs=j.at("environments");
        for(auto& i:p.instances) if(envs.contains(i.id)) {
            std::string plain; if(!decrypt(key_.data(),envs.at(i.id),aad(p.id,i.id),plain)) return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
            try { i.environment=parseEnvironment(plain); }
            catch(...) { sodium_memzero(plain.data(),plain.size()); throw; }
            sodium_memzero(plain.data(),plain.size());
        }
        out.push_back(std::move(p));
    } return out; } catch(...) { return std::unexpected(error(StoreErrorKind::CorruptFile)); }
}
std::expected<void,StoreError> ProjectStore::add(const Project& p) {
    if(!unlocked_) return std::unexpected(error(StoreErrorKind::VaultLocked));
    if(!valid(p)) return std::unexpected(error(StoreErrorKind::InvalidProject));
    auto data=load(file_); if(!data) return std::unexpected(data.error());
    try {
        if(vaultInitialized_) {
            if((*data)["vault"].is_null() || !verifyVault((*data)["vault"],key_.data(),pendingSalt_))
                return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
        } else {
            if(!(*data)["vault"].is_null())
                return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
            json v; if(!encrypt(key_.data(),marker,verifyAd,v)) return std::unexpected(error(StoreErrorKind::CryptoFailure));
            (*data)["vault"]={{"algorithm","argon2id13"},{"opslimit",ops},{"memlimit",mem},{"salt",hex(pendingSalt_.data(),pendingSalt_.size())},{"verifier",v}};
        }
        if((*data)["projects"].size()>=10000) return std::unexpected(error(StoreErrorKind::InvalidProject));
        for(const auto& old:(*data)["projects"]) if(old.at("metadata").at("id")==p.id) return std::unexpected(error(StoreErrorKind::AlreadyExists));
        json record={{"metadata",projectJson(p)},{"environments",json::object()}};
        for(const auto& i:p.instances) if(!i.environment.empty()) {
            json values=i.environment; auto plain=values.dump();
            for(auto it=values.begin();it!=values.end();++it)
                sodium_memzero(it.value().get_ref<std::string&>().data(),it.value().get_ref<std::string&>().size());
            json encrypted;
            if(plain.size()+crypto_aead_xchacha20poly1305_ietf_ABYTES>maxCipherHexBytes/2) {
                sodium_memzero(plain.data(),plain.size()); return std::unexpected(error(StoreErrorKind::InvalidProject));
            }
            if(!encrypt(key_.data(),plain,aad(p.id,i.id),encrypted)) { sodium_memzero(plain.data(),plain.size()); return std::unexpected(error(StoreErrorKind::CryptoFailure)); }
            sodium_memzero(plain.data(),plain.size()); record["environments"][i.id]=std::move(encrypted);
        }
        (*data)["projects"].push_back(std::move(record));
        if(auto ec=save(file_,*data)) return std::unexpected(error(StoreErrorKind::Io,ec));
        vaultInitialized_=true; return {};
    } catch(...) { return std::unexpected(error(StoreErrorKind::InvalidProject)); }
}

std::expected<void,StoreError> ProjectStore::addMetadata(const Project& p) {
    if(!valid(p) || std::any_of(p.instances.begin(),p.instances.end(),[](const Instance& instance) {
        return !instance.environment.empty() ||
            static_cast<int>(instance.stack)<0 || static_cast<int>(instance.stack)>3;
    }))
        return std::unexpected(error(StoreErrorKind::InvalidProject));
    auto data=load(file_); if(!data) return std::unexpected(data.error());
    try {
        if(unlocked_ && vaultInitialized_ &&
           ((*data)["vault"].is_null() || !verifyVault((*data)["vault"],key_.data(),pendingSalt_)))
            return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
        if((*data)["projects"].size()>=10000) return std::unexpected(error(StoreErrorKind::InvalidProject));
        for(const auto& old:(*data)["projects"])
            if(old.at("metadata").at("id")==p.id) return std::unexpected(error(StoreErrorKind::AlreadyExists));
        auto metadata=projectJson(p);
        (void)readProject(metadata);
        (*data)["projects"].push_back({{"metadata",std::move(metadata)},{"environments",json::object()}});
        if(auto ec=save(file_,*data)) return std::unexpected(error(StoreErrorKind::Io,ec));
        return {};
    } catch(...) { return std::unexpected(error(StoreErrorKind::CorruptFile)); }
}

std::expected<void,StoreError> ProjectStore::addInstanceMetadata(const ProjectId& id,const Instance& instance) {
    if(id.empty() || instance.id.empty() || !instance.environment.empty())
        return std::unexpected(error(StoreErrorKind::InvalidProject));
    auto data=load(file_); if(!data) return std::unexpected(data.error());
    try {
        if(unlocked_ && vaultInitialized_ &&
           ((*data)["vault"].is_null() || !verifyVault((*data)["vault"],key_.data(),pendingSalt_)))
            return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
        json* record=nullptr;
        for(auto& old:(*data)["projects"]) {
            if(old.at("metadata").at("id")==id) { record=&old; break; }
        }
        if(!record) return std::unexpected(error(StoreErrorKind::NotFound));
        auto project=readProject(record->at("metadata"));
        if(!valid(project)) return std::unexpected(error(StoreErrorKind::CorruptFile));
        for(const auto& existing:project.instances) if(existing.id==instance.id)
            return std::unexpected(error(StoreErrorKind::AlreadyExists));
        project.instances.push_back(instance);
        if(!valid(project)) return std::unexpected(error(StoreErrorKind::InvalidProject));
        record->at("metadata")=projectJson(project);
        if(auto ec=save(file_,*data)) return std::unexpected(error(StoreErrorKind::Io,ec));
        return {};
    } catch(...) { return std::unexpected(error(StoreErrorKind::CorruptFile)); }
}

std::expected<void,StoreError> ProjectStore::update(const Project& p) {
    if(!unlocked_) return std::unexpected(error(StoreErrorKind::VaultLocked));
    if(!valid(p)) return std::unexpected(error(StoreErrorKind::InvalidProject));
    auto data=load(file_); if(!data) return std::unexpected(data.error());
    try {
        if(vaultInitialized_) {
            if((*data)["vault"].is_null() || !verifyVault((*data)["vault"],key_.data(),pendingSalt_))
                return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
        } else if(!(*data)["vault"].is_null()) {
            return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
        } else {
            json v; if(!encrypt(key_.data(),marker,verifyAd,v)) return std::unexpected(error(StoreErrorKind::CryptoFailure));
            (*data)["vault"]={{"algorithm","argon2id13"},{"opslimit",ops},{"memlimit",mem},{"salt",hex(pendingSalt_.data(),pendingSalt_.size())},{"verifier",v}};
        }
        auto it=std::find_if((*data)["projects"].begin(),(*data)["projects"].end(),[&](const json& r) {
            return r.at("metadata").at("id")==p.id;
        });
        if(it==(*data)["projects"].end()) return std::unexpected(error(StoreErrorKind::NotFound));
        const auto old=readProject(it->at("metadata"));
        if(!valid(old)) return std::unexpected(error(StoreErrorKind::CorruptFile));
        json envs=json::object();
        for(const auto& instance:p.instances) if(!instance.environment.empty()) {
            const auto plain=json(instance.environment).dump();
            if(plain.size()+crypto_aead_xchacha20poly1305_ietf_ABYTES>maxCipherHexBytes/2)
                return std::unexpected(error(StoreErrorKind::InvalidProject));
            json encrypted;
            if(!encrypt(key_.data(),plain,aad(p.id,instance.id),encrypted))
                return std::unexpected(error(StoreErrorKind::CryptoFailure));
            envs[instance.id]=std::move(encrypted);
        }
        it->at("metadata")=projectJson(p); it->at("environments")=std::move(envs);
        if(auto ec=save(file_,*data)) return std::unexpected(error(StoreErrorKind::Io,ec));
        vaultInitialized_=true; return {};
    } catch(...) { return std::unexpected(error(StoreErrorKind::CorruptFile)); }
}

std::expected<void,StoreError> ProjectStore::updateMetadata(const Project& p) {
    if(!valid(p)) return std::unexpected(error(StoreErrorKind::InvalidProject));
    for(const auto& instance:p.instances)
        if(!instance.environment.empty()) return std::unexpected(error(StoreErrorKind::InvalidProject));
    auto data=load(file_); if(!data) return std::unexpected(data.error());
    try {
        if(unlocked_ && vaultInitialized_ &&
           ((*data)["vault"].is_null() || !verifyVault((*data)["vault"],key_.data(),pendingSalt_)))
            return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
        auto it=std::find_if((*data)["projects"].begin(),(*data)["projects"].end(),[&](const json& r) {
            return r.at("metadata").at("id")==p.id;
        });
        if(it==(*data)["projects"].end()) return std::unexpected(error(StoreErrorKind::NotFound));
        const auto old=readProject(it->at("metadata"));
        if(!valid(old)) return std::unexpected(error(StoreErrorKind::CorruptFile));
        if(old.instances.size()!=p.instances.size()) return std::unexpected(error(StoreErrorKind::InvalidProject));
        std::set<std::string> oldIds;
        for(const auto& instance:old.instances) oldIds.insert(instance.id);
        for(const auto& instance:p.instances)
            if(!oldIds.erase(instance.id)) return std::unexpected(error(StoreErrorKind::InvalidProject));
        if(!oldIds.empty()) return std::unexpected(error(StoreErrorKind::InvalidProject));
        it->at("metadata")=projectJson(p);
        if(auto ec=save(file_,*data)) return std::unexpected(error(StoreErrorKind::Io,ec));
        return {};
    } catch(...) { return std::unexpected(error(StoreErrorKind::CorruptFile)); }
}

std::expected<void,StoreError> ProjectStore::remove(const ProjectId& id) {
    if(id.empty()) return std::unexpected(error(StoreErrorKind::InvalidProject));
    auto data=load(file_); if(!data) return std::unexpected(data.error());
    if(unlocked_ && vaultInitialized_ &&
       ((*data)["vault"].is_null() || !verifyVault((*data)["vault"],key_.data(),pendingSalt_)))
        return std::unexpected(error(StoreErrorKind::VaultAuthenticationFailed));
    try {
        auto& projects=(*data)["projects"];
        auto it=std::find_if(projects.begin(),projects.end(),[&](const json& r) {
            return r.at("metadata").at("id")==id;
        });
        if(it==projects.end()) return std::unexpected(error(StoreErrorKind::NotFound));
        const auto project=readProject(it->at("metadata"));
        if(!valid(project)) return std::unexpected(error(StoreErrorKind::CorruptFile));
        projects.erase(it);
        if(auto ec=save(file_,*data)) return std::unexpected(error(StoreErrorKind::Io,ec));
        return {};
    } catch(...) { return std::unexpected(error(StoreErrorKind::CorruptFile)); }
}
}
