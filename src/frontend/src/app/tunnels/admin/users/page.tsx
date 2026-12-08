"use client";

/**
 * 管理區「使用者與權限 → 使用者」：新增帳號與每個帳號（停用、管理員角色、語言、重設兩步驟、登入、token、AI 活動）。以前是網站
 * 設定頁的一個分頁；舊的 `/tunnels/settings?tab=users` 會轉到這裡。只有管理員。
 * The admin section's Users & access → Users: new accounts and every account (disable, admin role, language, 2FA reset, sign-ins,
 * tokens, AI activity). Formerly a tab of the site settings page; the old `/tunnels/settings?tab=users` redirects
 * here. Admins only.
 */
import React from "react";
import { AdminGate } from "@/components/layout/AdminViews";
import { UsersList } from "@/components/users/UsersList";

export default function AdminUsersPage() {
    return (
        <AdminGate>
            <div className="animate-fade-in-up">
                {/* 標題區在 UsersList 裡（「新增使用者」按鈕要用清單的資料）。/ The header lives in UsersList ("New user" needs the list). */}
                <UsersList />
            </div>
        </AdminGate>
    );
}
