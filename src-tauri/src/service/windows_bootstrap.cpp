// Fixed-purpose Windows service bootstrap. No inference, tools, app settings,
// browser or control socket runs as SYSTEM. Only the installing account's
// normal-user process may execute the provider.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <ntsecapi.h>
#include <sddl.h>
#include <aclapi.h>
#include <userenv.h>
#include <winsafer.h>
#include <shlobj.h>
#include <shellapi.h>
#include <string>
#include <vector>
#include <stdexcept>
#include <memory>
#include <algorithm>

struct Handle { HANDLE h=nullptr; ~Handle(){if(h&&h!=INVALID_HANDLE_VALUE)CloseHandle(h);} };
struct Local { void* p=nullptr; ~Local(){if(p)LocalFree(p);} };
struct Config {std::wstring name,sid,exe,data,resources;};
static SERVICE_STATUS_HANDLE status_handle=nullptr;
static HANDLE stop_event=nullptr;
static std::wstring installation;
static Config config;
static bool diagnostics_ready=false;
static void check(BOOL ok,const char* operation){if(!ok)throw std::runtime_error(std::string(operation)+" (Windows error "+std::to_string(GetLastError())+")");}
static void ntcheck(NTSTATUS status,const char* operation){if(status)throw std::runtime_error(std::string(operation)+" (Windows error "+std::to_string(LsaNtStatusToWinError(status))+")");}
static std::wstring quote(const std::wstring& value){
 std::wstring result=L"\"";unsigned slash=0;
 for(wchar_t c:value){if(c==L'\\'){slash++;continue;}if(c==L'\"'){result.append(slash*2+1,L'\\');result+=c;}else{result.append(slash,L'\\');result+=c;}slash=0;}
 result.append(slash*2,L'\\');return result+L"\"";
}
static std::wstring parent(const std::wstring& path){auto pos=path.find_last_of(L"\\/");return pos==std::wstring::npos?L"":path.substr(0,pos);}
static bool safe_name(const std::wstring& value){return value.size()==32&&value.substr(0,8)==L"HStudio-"&&value.find_first_not_of(L"0123456789abcdef",8)==std::wstring::npos;}
static void report(DWORD state,DWORD error=0){SERVICE_STATUS status{};status.dwServiceType=SERVICE_WIN32_OWN_PROCESS;status.dwCurrentState=state;status.dwControlsAccepted=state==SERVICE_RUNNING?SERVICE_ACCEPT_STOP|SERVICE_ACCEPT_SHUTDOWN:0;status.dwWin32ExitCode=error;status.dwWaitHint=state==SERVICE_START_PENDING?30000:0;check(SetServiceStatus(status_handle,&status),"Report service status");}
static void diagnostic(const std::string& text){
 if(!diagnostics_ready)return;
 auto path=installation+L"\\last-error.txt";
 Handle file{CreateFileW(path.c_str(),GENERIC_WRITE,FILE_SHARE_READ,nullptr,CREATE_ALWAYS,FILE_ATTRIBUTE_NORMAL|FILE_FLAG_OPEN_REPARSE_POINT,nullptr)};
 if(file.h!=INVALID_HANDLE_VALUE){DWORD written=0;WriteFile(file.h,text.data(),(DWORD)text.size(),&written,nullptr);FlushFileBuffers(file.h);}
}
static void immutable(const std::wstring& path,bool directory,bool ancestor=false){
 DWORD attributes=GetFileAttributesW(path.c_str());check(attributes!=INVALID_FILE_ATTRIBUTES,"Read bootstrap path");
 if((attributes&FILE_ATTRIBUTE_REPARSE_POINT)||bool(attributes&FILE_ATTRIBUTE_DIRECTORY)!=directory)throw std::runtime_error("The protected bootstrap path is invalid");
 Local descriptor,system,admins,installer;PSID owner=nullptr;PACL dacl=nullptr;
 check(ConvertStringSidToSidW(L"S-1-5-18",&system.p),"System SID");check(ConvertStringSidToSidW(L"S-1-5-32-544",&admins.p),"Administrator SID");
 check(ConvertStringSidToSidW(L"S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",&installer.p),"Windows installer identity");
 DWORD result=GetNamedSecurityInfoW(const_cast<wchar_t*>(path.c_str()),SE_FILE_OBJECT,OWNER_SECURITY_INFORMATION|DACL_SECURITY_INFORMATION,&owner,nullptr,&dacl,nullptr,&descriptor.p);
 if(result!=ERROR_SUCCESS||!dacl||(!EqualSid(owner,system.p)&&!EqualSid(owner,admins.p)&&!(ancestor&&EqualSid(owner,installer.p))))throw std::runtime_error("The bootstrap must be owned by Windows or Administrators");
 const ACCESS_MASK writes=(ancestor?0:FILE_WRITE_DATA|FILE_APPEND_DATA|FILE_WRITE_EA|FILE_WRITE_ATTRIBUTES|GENERIC_WRITE)|FILE_DELETE_CHILD|DELETE|WRITE_DAC|WRITE_OWNER|GENERIC_ALL;
 for(DWORD i=0;i<dacl->AceCount;i++){void* raw=nullptr;check(GetAce(dacl,i,&raw),"Read bootstrap permissions");auto header=(ACE_HEADER*)raw;if(header->AceFlags&INHERIT_ONLY_ACE)continue;
  if(header->AceType==ACCESS_ALLOWED_ACE_TYPE){auto ace=(ACCESS_ALLOWED_ACE*)raw;PSID sid=&ace->SidStart;if((ace->Mask&writes)&&!EqualSid(sid,system.p)&&!EqualSid(sid,admins.p)&&!(ancestor&&EqualSid(sid,installer.p)))throw std::runtime_error("The bootstrap is writable by an ordinary account");}
  else if(header->AceType!=ACCESS_DENIED_ACE_TYPE)throw std::runtime_error("Unsupported bootstrap permissions");
 }
 if(!directory){Handle file{CreateFileW(path.c_str(),FILE_READ_ATTRIBUTES,FILE_SHARE_READ,nullptr,OPEN_EXISTING,FILE_FLAG_OPEN_REPARSE_POINT,nullptr)};check(file.h!=INVALID_HANDLE_VALUE,"Inspect bootstrap file");BY_HANDLE_FILE_INFORMATION info{};check(GetFileInformationByHandle(file.h,&info),"Bootstrap file identity");if(info.nNumberOfLinks!=1)throw std::runtime_error("Bootstrap files must not have hard links");}
}
static void read_exact(HANDLE file,void* target,DWORD size){DWORD got=0;check(ReadFile(file,target,size,&got,nullptr)&&got==size,"Read bootstrap configuration");}
static std::wstring read_string(HANDLE file){DWORD count=0;read_exact(file,&count,sizeof(count));if(!count||count>32768)throw std::runtime_error("Invalid bootstrap configuration length");std::wstring out(count,L'\0');read_exact(file,out.data(),count*sizeof(wchar_t));if(out.find_first_of(L"\r\n")!=std::wstring::npos||out.find(L'\0')!=std::wstring::npos)throw std::runtime_error("Invalid bootstrap configuration text");return out;}
static Config load(const std::wstring& service){
 std::vector<wchar_t> exe(32768);DWORD count=GetModuleFileNameW(nullptr,exe.data(),(DWORD)exe.size());check(count&&count<exe.size(),"Bootstrap executable path");std::wstring executable(exe.data(),count);installation=parent(executable);
 PWSTR common=nullptr;check(SUCCEEDED(SHGetKnownFolderPath(FOLDERID_ProgramData,0,nullptr,&common)),"Windows data directory");std::wstring expected=std::wstring(common)+L"\\hStudio\\Services\\"+service;CoTaskMemFree(common);
 if(_wcsicmp(expected.c_str(),installation.c_str()))throw std::runtime_error("Unexpected bootstrap installation directory");
 for(std::wstring path=parent(parent(parent(installation)));!path.empty();path=parent(path)){if(path.size()==2&&path[1]==L':')path+=L"\\";immutable(path,true,true);if(path.size()==3)break;}
 immutable(parent(parent(installation)),true);immutable(parent(installation),true);immutable(installation,true);immutable(executable,false);immutable(installation+L"\\service.config",false);diagnostics_ready=true;
 Handle file{CreateFileW((installation+L"\\service.config").c_str(),GENERIC_READ,FILE_SHARE_READ,nullptr,OPEN_EXISTING,FILE_FLAG_OPEN_REPARSE_POINT,nullptr)};check(file.h!=INVALID_HANDLE_VALUE,"Open bootstrap configuration");char magic[8];read_exact(file.h,magic,8);if(memcmp(magic,"HSTBOOT1",8))throw std::runtime_error("Invalid bootstrap configuration");
 Config c{read_string(file.h),read_string(file.h),read_string(file.h),read_string(file.h),read_string(file.h)};
 if(c.name!=service||!safe_name(c.name))throw std::runtime_error("Bootstrap identity mismatch");
 for(const auto* path:{&c.exe,&c.data,&c.resources}){if(path->size()<3||(*path)[1]!=L':'||(*path)[2]!=L'\\')throw std::runtime_error("Bootstrap paths must be absolute local paths");}
 return c;
}
static void enable(const wchar_t* name){Handle token;check(OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY|TOKEN_ADJUST_PRIVILEGES,&token.h),"Bootstrap token");TOKEN_PRIVILEGES privileges{};privileges.PrivilegeCount=1;check(LookupPrivilegeValueW(nullptr,name,&privileges.Privileges[0].Luid),"Required bootstrap privilege");privileges.Privileges[0].Attributes=SE_PRIVILEGE_ENABLED;SetLastError(0);check(AdjustTokenPrivileges(token.h,FALSE,&privileges,0,nullptr,nullptr)&&GetLastError()==ERROR_SUCCESS,"Enable bootstrap privilege");}
static LSA_STRING ansi(const char* value){LSA_STRING s{};s.Buffer=const_cast<char*>(value);s.Length=(USHORT)strlen(value);s.MaximumLength=s.Length;return s;}
struct User {
 HANDLE token=nullptr,primary=nullptr,normal=nullptr;HANDLE lsa=nullptr;void* profile=nullptr;PROFILEINFOW info{};void* environment=nullptr;SAFER_LEVEL_HANDLE level=nullptr;
 ~User(){if(environment)DestroyEnvironmentBlock(environment);if(info.hProfile&&primary)UnloadUserProfile(primary,info.hProfile);if(normal)CloseHandle(normal);if(level)SaferCloseLevel(level);if(primary)CloseHandle(primary);if(token)CloseHandle(token);if(profile)LsaFreeReturnBuffer(profile);if(lsa)LsaDeregisterLogonProcess(lsa);}
};
static void logon(User& user){
 for(auto privilege:{SE_TCB_NAME,SE_ASSIGNPRIMARYTOKEN_NAME,SE_INCREASE_QUOTA_NAME,SE_BACKUP_NAME,SE_RESTORE_NAME})enable(privilege);
 LSA_STRING origin=ansi("hStudio");LSA_OPERATIONAL_MODE mode;ntcheck(LsaRegisterLogonProcess(&origin,&user.lsa,&mode),"Register Windows logon process");
 // Windows OpenSSH uses MSV1_0 S4U for local SAM accounts and Kerberos S4U
 // for domain accounts. Entra-only identities are explicitly unsupported.
 if(config.sid.rfind(L"S-1-12-1-",0)==0)throw std::runtime_error("Before-login access is unavailable for this Microsoft Entra account. Open hStudio after signing in.");
 Local expected_sid;check(ConvertStringSidToSidW(config.sid.c_str(),&expected_sid.p),"Configured provider identity");DWORD name_size=0,domain_size=0;SID_NAME_USE kind;LookupAccountSidW(nullptr,expected_sid.p,nullptr,&name_size,nullptr,&domain_size,&kind);if(!name_size||name_size>32768||domain_size>32768)throw std::runtime_error("Windows could not resolve the provider account. Check the account and, for a domain account, its network connection");std::vector<wchar_t> resolved_name(name_size),resolved_domain(domain_size);check(LookupAccountSidW(nullptr,expected_sid.p,resolved_name.data(),&name_size,resolved_domain.data(),&domain_size,&kind),"Resolve current provider account");if(kind!=SidTypeUser)throw std::runtime_error("The configured identity is not a Windows user account");std::wstring name(resolved_name.data()),domain(resolved_domain.data());
 wchar_t computer[MAX_COMPUTERNAME_LENGTH+1];DWORD length=MAX_COMPUTERNAME_LENGTH+1;check(GetComputerNameW(computer,&length),"Computer account domain");bool local=_wcsicmp(domain.c_str(),computer)==0;std::wstring account=domain+L"\\"+name;
 LSA_STRING package=ansi(local?MSV1_0_PACKAGE_NAME:MICROSOFT_KERBEROS_NAME_A);ULONG package_id;ntcheck(LsaLookupAuthenticationPackage(user.lsa,&package,&package_id),"Windows authentication package");
 std::wstring principal=local?name:account;std::wstring realm=local?L".":L"";size_t size=local?sizeof(MSV1_0_S4U_LOGON):sizeof(KERB_S4U_LOGON);std::vector<unsigned char> auth(size+(principal.size()+realm.size())*sizeof(wchar_t));
 auto principal_ptr=(wchar_t*)(auth.data()+size);memcpy(principal_ptr,principal.data(),principal.size()*sizeof(wchar_t));auto realm_ptr=principal_ptr+principal.size();memcpy(realm_ptr,realm.data(),realm.size()*sizeof(wchar_t));
 if(local){auto value=(MSV1_0_S4U_LOGON*)auth.data();value->MessageType=MsV1_0S4ULogon;value->UserPrincipalName={(USHORT)(principal.size()*2),(USHORT)(principal.size()*2),principal_ptr};value->DomainName={(USHORT)(realm.size()*2),(USHORT)(realm.size()*2),realm_ptr};}
 else{auto value=(KERB_S4U_LOGON*)auth.data();value->MessageType=KerbS4ULogon;value->ClientUpn={(USHORT)(principal.size()*2),(USHORT)(principal.size()*2),principal_ptr};}
 TOKEN_SOURCE source{};memcpy(source.SourceName,"hStudio",7);check(AllocateLocallyUniqueId(&source.SourceIdentifier),"Windows logon source");ULONG profile_length;LUID logon;QUOTA_LIMITS quotas;NTSTATUS substatus;
 NTSTATUS status=LsaLogonUser(user.lsa,&origin,Network,package_id,auth.data(),(ULONG)auth.size(),nullptr,&source,&user.profile,&profile_length,&logon,&user.token,&quotas,&substatus);ntcheck(status,"Passwordless Windows account logon");
 DWORD needed=0;GetTokenInformation(user.token,TokenUser,nullptr,0,&needed);std::vector<unsigned char> identity(needed);check(GetTokenInformation(user.token,TokenUser,identity.data(),needed,&needed),"Provider identity");Local expected;check(ConvertStringSidToSidW(config.sid.c_str(),&expected.p),"Configured account identity");if(!EqualSid(((TOKEN_USER*)identity.data())->User.Sid,expected.p))throw std::runtime_error("Windows returned a different provider account");
 check(DuplicateTokenEx(user.token,TOKEN_ALL_ACCESS,nullptr,SecurityImpersonation,TokenPrimary,&user.primary),"Provider primary token");user.info.dwSize=sizeof(PROFILEINFOW);user.info.dwFlags=PI_NOUI;user.info.lpUserName=name.data();check(LoadUserProfileW(user.primary,&user.info),"Load provider user profile");
 check(SaferCreateLevel(SAFER_SCOPEID_MACHINE,SAFER_LEVELID_NORMALUSER,SAFER_LEVEL_OPEN,&user.level,nullptr),"Normal-user security level");check(SaferComputeTokenFromLevel(user.level,user.primary,&user.normal,0,nullptr),"Normal-user provider token");Local medium;check(ConvertStringSidToSidW(L"S-1-16-8192",&medium.p),"Normal-user integrity");TOKEN_MANDATORY_LABEL label{{medium.p,SE_GROUP_INTEGRITY}};check(SetTokenInformation(user.normal,TokenIntegrityLevel,&label,sizeof(label)+GetLengthSid(medium.p)),"Normal-user integrity level");check(CreateEnvironmentBlock(&user.environment,user.normal,FALSE),"Provider user environment");
}
static void verify_normal_token(HANDLE token){
 DWORD needed=0;GetTokenInformation(token,TokenUser,nullptr,0,&needed);std::vector<unsigned char> user(needed);check(GetTokenInformation(token,TokenUser,user.data(),needed,&needed),"Verify normal-user identity");Local expected;check(ConvertStringSidToSidW(config.sid.c_str(),&expected.p),"Expected provider account");if(!EqualSid(((TOKEN_USER*)user.data())->User.Sid,expected.p))throw std::runtime_error("Normal-user provider identity changed");
 Handle identity;check(DuplicateToken(token,SecurityIdentification,&identity.h),"Verify normal-user groups");
 for(auto text:{L"S-1-5-32-544",L"S-1-5-32-547"}){Local group;check(ConvertStringSidToSidW(text,&group.p),"Restricted group identity");BOOL member=TRUE;check(CheckTokenMembership(identity.h,group.p,&member),"Verify restricted group");if(member)throw std::runtime_error("The provider token still has administrative group rights");}
 needed=0;GetTokenInformation(token,TokenPrivileges,nullptr,0,&needed);std::vector<unsigned char> data(needed);check(GetTokenInformation(token,TokenPrivileges,data.data(),needed,&needed),"Verify normal-user privileges");auto privileges=(TOKEN_PRIVILEGES*)data.data();
 for(auto name:{SE_CREATE_TOKEN_NAME,SE_TCB_NAME,SE_DEBUG_NAME,SE_BACKUP_NAME,SE_RESTORE_NAME,SE_TAKE_OWNERSHIP_NAME,SE_ASSIGNPRIMARYTOKEN_NAME,SE_IMPERSONATE_NAME,SE_LOAD_DRIVER_NAME,SE_SECURITY_NAME,SE_RELABEL_NAME,SE_SYSTEM_ENVIRONMENT_NAME,SE_MANAGE_VOLUME_NAME,SE_TRUSTED_CREDMAN_ACCESS_NAME,SE_DELEGATE_SESSION_USER_IMPERSONATE_NAME}){LUID id{};if(!LookupPrivilegeValueW(nullptr,name,&id))continue;for(DWORD i=0;i<privileges->PrivilegeCount;i++)if(privileges->Privileges[i].Luid.LowPart==id.LowPart&&privileges->Privileges[i].Luid.HighPart==id.HighPart)throw std::runtime_error("The provider token retains an administrative privilege");}
 needed=0;GetTokenInformation(token,TokenIntegrityLevel,nullptr,0,&needed);data.resize(needed);check(GetTokenInformation(token,TokenIntegrityLevel,data.data(),needed,&needed),"Verify provider integrity");auto sid=((TOKEN_MANDATORY_LABEL*)data.data())->Label.Sid;auto count=*GetSidSubAuthorityCount(sid);if(!count||*GetSidSubAuthority(sid,count-1)!=SECURITY_MANDATORY_MEDIUM_RID)throw std::runtime_error("The provider token does not have normal-user integrity");
}
struct Desktop {HWINSTA station=nullptr;HDESK desktop=nullptr;~Desktop(){if(desktop)CloseDesktop(desktop);if(station)CloseWindowStation(station);}};
static std::wstring private_desktop(Desktop& objects){
 GUID guid{};check(SUCCEEDED(CoCreateGuid(&guid)),"Private desktop identifier");wchar_t identifier[40];check(StringFromGUID2(guid,identifier,40)!=0,"Private desktop identifier");std::wstring name=L"hStudio-"+std::wstring(identifier);Local sd;std::wstring sddl=L"D:P(A;;GA;;;SY)(A;;GA;;;"+config.sid+L")S:(ML;;NW;;;ME)";check(ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(),SDDL_REVISION_1,&sd.p,nullptr),"Private desktop permissions");SECURITY_ATTRIBUTES attributes{sizeof(attributes),sd.p,FALSE};HWINSTA original=GetProcessWindowStation();objects.station=CreateWindowStationW(name.c_str(),0,WINSTA_ALL_ACCESS,&attributes);check(objects.station!=nullptr,"Private window station");if(GetLastError()==ERROR_ALREADY_EXISTS)throw std::runtime_error("The private window station already exists");check(SetProcessWindowStation(objects.station),"Select private window station");objects.desktop=CreateDesktopW(L"Default",nullptr,nullptr,0,(STANDARD_RIGHTS_REQUIRED|0x1FF),&attributes);DWORD error=GetLastError();check(SetProcessWindowStation(original),"Restore bootstrap window station");SetLastError(error);check(objects.desktop!=nullptr,"Private provider desktop");return name+L"\\Default";
}
struct OutputCapture {
 Handle read,write,input;std::vector<unsigned char> attributes;LPPROC_THREAD_ATTRIBUTE_LIST list=nullptr;HANDLE allowed[2]{};std::string text;
 OutputCapture(){SECURITY_ATTRIBUTES security{sizeof(security),nullptr,TRUE};check(CreatePipe(&read.h,&write.h,&security,0),"Provider diagnostic pipe");check(SetHandleInformation(read.h,HANDLE_FLAG_INHERIT,0),"Protect diagnostic reader");input.h=CreateFileW(L"NUL",GENERIC_READ,FILE_SHARE_READ|FILE_SHARE_WRITE,&security,OPEN_EXISTING,FILE_ATTRIBUTE_NORMAL,nullptr);check(input.h!=INVALID_HANDLE_VALUE,"Provider empty input");SIZE_T size=0;InitializeProcThreadAttributeList(nullptr,1,0,&size);attributes.resize(size);list=(LPPROC_THREAD_ATTRIBUTE_LIST)attributes.data();check(InitializeProcThreadAttributeList(list,1,0,&size),"Provider handle allowlist");allowed[0]=write.h;allowed[1]=input.h;check(UpdateProcThreadAttribute(list,0,PROC_THREAD_ATTRIBUTE_HANDLE_LIST,allowed,sizeof(allowed),nullptr,nullptr),"Provider standard handles");}
 ~OutputCapture(){if(list)DeleteProcThreadAttributeList(list);}
 void close_writer(){if(write.h){CloseHandle(write.h);write.h=nullptr;}}
 void drain(){for(int i=0;i<32;i++){DWORD available=0;if(!PeekNamedPipe(read.h,nullptr,0,nullptr,&available,nullptr)||!available)return;char bytes[4096];DWORD count=0;if(!ReadFile(read.h,bytes,(DWORD)std::min(size_t(available),sizeof(bytes)),&count,nullptr)||!count)return;text.append(bytes,size_t(count));if(text.size()>65536)text.erase(0,text.size()-65536);}}
};
static DWORD WINAPI control(DWORD code,DWORD,void*,void*){if(code==SERVICE_CONTROL_STOP||code==SERVICE_CONTROL_SHUTDOWN){SetEvent(stop_event);return NO_ERROR;}return ERROR_CALL_NOT_IMPLEMENTED;}
static void WINAPI service_main(DWORD,wchar_t**){
 try{
  status_handle=RegisterServiceCtrlHandlerExW(config.name.c_str(),control,nullptr);check(status_handle!=nullptr,"Register service controls");report(SERVICE_START_PENDING);
  Handle stop{CreateEventW(nullptr,TRUE,FALSE,nullptr)};check(stop.h!=nullptr,"Service cancellation");stop_event=stop.h;
  User user;logon(user);verify_normal_token(user.normal);Desktop desktop;auto window=private_desktop(desktop);Handle job{CreateJobObjectW(nullptr,nullptr)};check(job.h!=nullptr,"Provider process group");JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};limits.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;check(SetInformationJobObject(job.h,JobObjectExtendedLimitInformation,&limits,sizeof(limits)),"Provider process cleanup");
  std::wstring command=quote(config.exe)+L" --headless --windows-worker --service-name "+config.name+L" --owner-sid "+config.sid+L" --data-dir "+quote(config.data)+L" --resources "+quote(config.resources);OutputCapture output;STARTUPINFOEXW startup{};startup.StartupInfo.cb=sizeof(startup);startup.StartupInfo.lpDesktop=window.data();startup.StartupInfo.dwFlags=STARTF_USESTDHANDLES;startup.StartupInfo.hStdInput=output.input.h;startup.StartupInfo.hStdOutput=output.write.h;startup.StartupInfo.hStdError=output.write.h;startup.lpAttributeList=output.list;PROCESS_INFORMATION process{};
  check(CreateProcessAsUserW(user.normal,config.exe.c_str(),command.data(),nullptr,nullptr,TRUE,CREATE_SUSPENDED|CREATE_NO_WINDOW|CREATE_UNICODE_ENVIRONMENT|EXTENDED_STARTUPINFO_PRESENT,user.environment,config.data.c_str(),&startup.StartupInfo,&process),"Start normal-user provider");Handle child{process.hProcess},thread{process.hThread};if(!AssignProcessToJobObject(job.h,child.h)){DWORD error=GetLastError();TerminateProcess(child.h,1);WaitForSingleObject(child.h,30000);SetLastError(error);check(FALSE,"Own provider process group");}check(ResumeThread(thread.h)!=DWORD(-1),"Resume provider");output.close_writer();DeleteFileW((installation+L"\\last-error.txt").c_str());report(SERVICE_RUNNING);
  HANDLE handles[]={stop.h,child.h};DWORD reason=WAIT_TIMEOUT;while(reason==WAIT_TIMEOUT){output.drain();reason=WaitForMultipleObjects(2,handles,FALSE,100);}DWORD exit=0;
  if(reason==WAIT_OBJECT_0){report(SERVICE_STOP_PENDING);check(TerminateJobObject(job.h,0),"Stop provider processes");WaitForSingleObject(child.h,30000);}
  else if(reason==WAIT_OBJECT_0+1){check(GetExitCodeProcess(child.h,&exit),"Provider exit status");TerminateJobObject(job.h,exit);output.drain();if(exit)diagnostic(output.text.empty()?"The provider process exited with code "+std::to_string(exit)+". Open hStudio and check Activity for the file or runtime error.":output.text);}
  else throw std::runtime_error("Cannot wait for provider process");stop_event=nullptr;
  // Report fully stopped only after every process/job/profile reference has
  // been released. The SCM process exits immediately after this function.
  report(SERVICE_STOP_PENDING);
  if(exit)throw std::runtime_error(output.text.empty()?"Provider process exited with code "+std::to_string(exit):output.text);
 }catch(const std::exception& error){diagnostic(error.what());stop_event=nullptr;if(status_handle){try{report(SERVICE_STOPPED,ERROR_SERVICE_SPECIFIC_ERROR);}catch(...){}}return;}
 if(status_handle){try{report(SERVICE_STOPPED);}catch(...){}}
}
int WINAPI wWinMain(HINSTANCE,HINSTANCE,wchar_t*,int){
 if(!SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32))return 1;
 try{int argc=0;wchar_t** argv=CommandLineToArgvW(GetCommandLineW(),&argc);if(!argv)return 2;std::wstring name=argc==3&&std::wstring(argv[1])==L"--service-name"?argv[2]:L"";LocalFree(argv);if(!safe_name(name))return 2;config=load(name);SERVICE_TABLE_ENTRYW table[]={{config.name.data(),service_main},{nullptr,nullptr}};check(StartServiceCtrlDispatcherW(table),"Connect bootstrap to Service Control Manager");return 0;}catch(const std::exception& error){if(!installation.empty())diagnostic(error.what());return 1;}
}
